//! Launch one new background tab, without typing a shell command into a PTY.
//! The layout argv survives export/restart, so it must never contain the prompt.
mod first;
use super::super::{
    files::attachments::{self, Resolver},
    service::Delivery,
};
use super::*;
pub use first::FirstGate;
use std::{env, fs, os::unix::fs::DirBuilderExt, path::PathBuf};

// Quoted parameters are arguments, not source code. A login function (notably
// codex) must run in this shell, not via exec/env. Replay without the one-shot
// variables is a normal interactive shell, never a second prompt.
const START: &str = r#"set +x
if [ -z "${MUYUN_FIRST-}" ]; then exec "$0" -il; fi
set -- "$MUYUN_FIRST" "$MUYUN_ROOT" "$MUYUN_SOURCE" "$MUYUN_STARTING"
unset MUYUN_FIRST MUYUN_ROOT MUYUN_SOURCE MUYUN_STARTING
case "$3" in pi|codex|cc101|*/.local/bin/cc[1-9]*) ;; *) exit 125 ;; esac
builtin cd -P -- "$2" && [ . -ef "$2" ] || exit 125
command -v "$3" >/dev/null || exit 127
code=0
"$3" "${@:5}" -- "$1" || code=$?
set -- "$4"
if [ "$code" -ne 0 ] && [ -d "$1" ]; then exit "$code"; fi
exec "$0" -il"#;

// This empty directory contains no data. Its presence lets an early failing
// command exit its own PTY; after acknowledgement even a cancelled agent
// returns to a shell. Never issue tab.close on a possibly repurposed ID.
struct Starting(PathBuf);
impl Starting {
    fn new() -> Result<Self, Value> {
        let mut nonce = 0u128;
        // SAFETY: arc4random_buf fills the entire local integer.
        unsafe { libc::arc4random_buf((&mut nonce as *mut u128).cast(), 16) }
        let path = env::temp_dir().join(format!("muyun-start-{nonce:032x}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| error("unavailable"))?;
        Ok(Self(path))
    }
}
impl Drop for Starting {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

fn validate(source: &str, text: &str) -> Result<(), Value> {
    if text.len() > 64 * 1024 {
        return Err(error("too_large"));
    }
    if text.trim().is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(error("denied"));
    }
    if !matches!(source, "pi" | "codex") && !cc(source) {
        return Err(error("unsupported"));
    }
    if text.trim_start().starts_with(['/', '!', '>', '@'])
        || (cc(source) && matches!(text, "--no-mac" | "--shell"))
    {
        return Err(error("command_prompt"));
    }
    Ok(())
}
fn layout(
    shell: &str,
    workspace: &str,
    cwd: &str,
    source: &str,
    text: &str,
    guard: &Starting,
) -> Value {
    json!({"workspace_id":workspace,"focus":false,"root":{"type":"pane","cwd":cwd,
        "command":[shell,"-ilc",START,shell],
        "env":{"MUYUN_SOURCE":source,"MUYUN_ROOT":cwd,"MUYUN_FIRST":text,"MUYUN_STARTING":guard.0}}})
}
struct Pending {
    page: u64,
    serial: u64,
    workspace: String,
    source: String,
    pane: String,
    tab: String,
    terminal: Option<String>,
    next: Instant,
    until: Instant,
    _guard: Option<Starting>,
    first: Option<first::First>,
    receipt: Option<first::Receipt>,
}
#[derive(Default)]
pub struct Starts {
    pending: Option<Pending>,
    clicks: HashMap<String, Instant>,
    resolver: Resolver,
    gate: FirstGate,
}
impl Starts {
    pub fn new(resolver: Resolver, gate: FirstGate) -> Self {
        Self {
            resolver,
            gate,
            ..Self::default()
        }
    }
    pub fn begin(&mut self, catalog: &Catalog, job: &Job) -> Result<(), Value> {
        let p = &job.params;
        let client = string(p, "clientId", 128)?;
        let source = string(p, "source", 16)?;
        let project = string(p, "projectId", 256)?;
        if !catalog.sources.iter().any(|row| row["id"] == source) {
            return Err(error("unsupported"));
        }
        let text = p["text"].as_str().ok_or_else(|| error("denied"))?;
        let files = p
            .get("attachments")
            .map(|ids| self.resolver.resolve(ids))
            .transpose()?
            .unwrap_or_default();
        let images = !files.is_empty();
        if images {
            attachments::verify_batch(&files)?;
            if p.get("command").is_some() {
                return Err(error("unsupported"));
            }
        }
        if !images || !text.is_empty() {
            validate(source, text)?;
        }
        let now = Instant::now();
        self.clicks.retain(|_, until| *until > now);
        if self.clicks.contains_key(client) {
            return Err(error("duplicate_request"));
        }
        if self.pending.is_some() || self.clicks.len() >= 4096 {
            return Err(error("busy"));
        }
        let cwd = catalog.tree["projects"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == project))
            .and_then(|r| r["path"].as_str())
            .ok_or_else(|| error("not_found"))?;
        let path = std::path::Path::new(cwd);
        if !path.is_absolute() || !path.is_dir() {
            return Err(error("original_folder_missing"));
        }
        let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        if !matches!(
            shell.as_str(),
            "/bin/zsh" | "/bin/bash" | "/bin/sh" | "/opt/homebrew/bin/zsh" | "/usr/local/bin/zsh"
        ) {
            return Err(error("unsupported_shell"));
        }
        let launch = catalog
            .launch
            .as_ref()
            .ok_or_else(|| error("unavailable"))?;
        let methods = Methods::query(launch);
        if !methods.enabled || images && !methods.first_images() {
            return Err(error("unsupported"));
        }
        if images {
            let target = actions::source(catalog, p)?;
            let panel = actions::source_controls(launch, &methods, &target)?;
            if panel["can"]["attach"] != true {
                return Err(error("unsupported_type"));
            }
        }
        let options = launch::options(catalog, launch, p)?;
        if images {
            self.clicks
                .insert(client.into(), now + Duration::from_secs(600));
            let request = json!({"workspace_id":project,"source":source,"cwd":cwd,"shell":shell,"client_id":client,"args":options});
            return self.start_images(launch, job, request);
        }
        let guard = Starting::new()?;
        // Never dispatch a numeric account through a shell alias or PATH shadow.
        let command = if cc(source) {
            let path = env::home_dir()
                .ok_or_else(|| error("unavailable"))?
                .join(".local/bin")
                .join(source);
            if !path
                .canonicalize()
                .is_ok_and(|p| p.file_name().is_some_and(|n| n == "ccenv"))
            {
                return Err(error("unavailable"));
            }
            path.to_str()
                .ok_or_else(|| error("unavailable"))?
                .to_owned()
        } else {
            source.to_owned()
        };
        let mut request = layout(&shell, project, cwd, &command, text, &guard);
        launch::apply(&mut request, &options);
        self.clicks
            .insert(client.into(), now + Duration::from_secs(600));
        let response = delivery::call(launch, "layout.apply", request).map_err(|e| {
            if e["code"] == "layout_apply_failed" {
                error("start_failed")
            } else {
                error("start_unknown")
            }
        })?;
        let result = &response["layout"];
        if result["workspace_id"] != project || result["root"]["type"] != "pane" {
            return Err(error("start_unknown"));
        }
        let pane = string(&result["root"], "pane_id", 256).map_err(|_| error("start_unknown"))?;
        let tab = string(result, "tab_id", 256).map_err(|_| error("start_unknown"))?;
        self.pending = Some(Pending {
            page: job.page,
            serial: job.id,
            workspace: project.into(),
            pane: pane.into(),
            tab: tab.into(),
            source: source.into(),
            terminal: None,
            next: now,
            until: now + Duration::from_secs(30),
            _guard: Some(guard),
            first: None,
            receipt: None,
        });
        Ok(())
    }
    pub fn poll(&mut self, catalog: &mut Catalog, page: u64) -> Option<Delivery> {
        let p = self.pending.as_mut()?;
        if page != p.page {
            self.pending = None;
            return None;
        }
        if Instant::now() < p.next {
            return None;
        }
        let mut result = p.progress(catalog, &self.resolver, &self.gate)?;
        if let Err(issue) = &mut result {
            if (p.first.is_some() || p.receipt.is_some())
                && issue["code"] != "start_cancelled"
                && issue["code"] != "start_failed"
            {
                if let Some(id) = p.recovery_terminal(catalog) {
                    issue["terminalSessionId"] = id.into();
                } else if issue["reason"] == "first_draft_verified" {
                    // The reader no longer identifies the same live terminal.
                    // Keep the residue warning but never relinquish the draft.
                    issue["reason"] = "binding_stale".into();
                }
            }
        }
        let id = p.serial;
        self.pending = None;
        Some(Delivery::Reply(page, id, result))
    }
}
impl Pending {
    fn same_pane(&self, row: &Value) -> bool {
        row["pane_id"] == self.pane
            && row["workspace_id"] == self.workspace
            && row["tab_id"] == self.tab
            && self
                .terminal
                .as_ref()
                .is_none_or(|t| row["terminal_id"] == *t)
    }
    fn same_source(&self, row: &Value) -> bool {
        row["agent"] == self.source || cc(&self.source) && row["agent"] == "claude"
    }
    fn check(&mut self, catalog: &mut Catalog) -> Option<Response> {
        if Instant::now() >= self.until {
            return Some(Err(error("start_unknown")));
        }
        self.next = Instant::now() + Duration::from_millis(180);
        let launch = catalog.launch.as_ref()?;
        let info = match delivery::call(launch, "pane.get", json!({"pane_id":self.pane})) {
            Ok(v) => v,
            Err(e) if e["code"] == "pane_not_found" => return Some(Err(error("start_failed"))),
            Err(_) => return None,
        };
        let row = &info["pane"];
        if !self.same_pane(row) {
            return Some(Err(error("start_unknown")));
        }
        if self.first.is_some() && (!self.same_source(row) || row["agent_status"] != "idle") {
            return None;
        }
        self.terminal = Some(row["terminal_id"].as_str()?.into());
        catalog.refresh_reader();
        let mut matches = catalog.live.agents.iter().filter(|agent| {
            agent["source"] == self.source
                && agent["projectId"] == self.workspace
                && agent["id"]
                    .as_str()
                    .and_then(|id| catalog.terminal_binding(id))
                    .is_some_and(|b| {
                        b["pane_id"] == self.pane
                            && b["terminal_id"] == row["terminal_id"]
                            && b["workspace_id"] == self.workspace
                    })
        });
        let session = matches.next()?;
        if matches.next().is_some() || self.first.is_some() && session["state"] != "idle" {
            return None;
        }
        Some(Ok(
            json!({"session":session,"starting":session["provisional"]==true}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_session_cwd_survives_login_scripts_for_every_source() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(home.join("repo/.git")).unwrap();
        fs::create_dir_all(home.join("repo/sub dir")).unwrap();
        fs::create_dir_all(home.join("checkout")).unwrap();
        fs::write(home.join("checkout/.git"), "gitdir: fixture").unwrap();
        fs::create_dir_all(home.join("plain")).unwrap();
        symlink(home.join("repo/sub dir"), home.join("alias")).unwrap();
        fs::write(home.join(".zshrc"),r#"
builtin cd /
function pi codex cc101 { [[ $1 == -- && $2 == hello ]] || exit 125; pwd -P > "$HOME/observed"; exit 0; }
"#).unwrap();
        let guard = Starting::new().unwrap();
        for kind in ["plain", "repo", "repo/sub dir", "checkout", "alias"] {
            let dir = home.join(kind);
            let cwd = dir.to_str().unwrap();
            for source in ["pi", "cc101", "codex"] {
                let value = layout("/bin/zsh", "workspace", cwd, source, "hello", &guard);
                let root = &value["root"];
                assert_eq!(root["cwd"], cwd);
                let mut command = std::process::Command::new("/bin/zsh");
                command
                    .env_clear()
                    .env("HOME", &home)
                    .env("ZDOTDIR", &home)
                    .env("PATH", "/usr/bin:/bin")
                    .args(
                        root["command"].as_array().unwrap()[1..]
                            .iter()
                            .map(|v| v.as_str().unwrap()),
                    );
                for (k, v) in root["env"].as_object().unwrap() {
                    command.env(k, v.as_str().unwrap());
                }
                let result = command.output().unwrap();
                assert!(result.status.success(), "{source} {kind}");
                assert_eq!(
                    fs::read_to_string(home.join("observed")).unwrap().trim(),
                    dir.canonicalize().unwrap().to_str().unwrap()
                );
                fs::remove_file(home.join("observed")).unwrap();
            }
        }
    }
    #[test]
    fn selected_launch_options_stay_separate_and_are_removed_from_environment() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_str().unwrap();
        let guard = Starting::new().unwrap();
        let args = [
            "-m",
            "my-model",
            "-c",
            "model_reasoning_effort=\"high\"",
            "-s",
            "workspace-write",
            "-a",
            "on-request",
        ]
        .map(str::to_owned);
        let mut value = layout("/bin/zsh", "test", cwd, "codex", "first message", &guard);
        launch::apply(&mut value, &args);
        let root = &value["root"];
        assert!(!root["command"].to_string().contains("my-model"));
        fs::write(
            dir.path().join(".zshrc"),
            r#"codex() {
            [[ -z ${MUYUN_OPTION_0+x} && -z ${MUYUN_OPTION_7+x} ]] || exit 95
            printf '%s\n' "$@" > "$HOME/received"
            exit 0
        }"#,
        )
        .unwrap();
        let mut c = std::process::Command::new("/bin/zsh");
        c.env_clear()
            .env("HOME", cwd)
            .env("ZDOTDIR", cwd)
            .env("PATH", "/bin:/usr/bin");
        c.args(
            root["command"].as_array().unwrap()[1..]
                .iter()
                .map(|v| v.as_str().unwrap()),
        );
        for (k, v) in root["env"].as_object().unwrap() {
            c.env(k, v.as_str().unwrap());
        }
        assert!(c.output().unwrap().status.success());
        let received = fs::read_to_string(dir.path().join("received")).unwrap();
        assert_eq!(
            received,
            format!("{}\n--\nfirst message\n", args.join("\n"))
        );
    }
    #[test]
    fn prompt_is_one_argument_and_not_part_of_the_saved_template() {
        let home = tempfile::tempdir().unwrap();
        let guard = Starting::new().unwrap();
        let dir = home.path().to_str().unwrap();
        let text = "界".repeat(21845) + "x";
        assert_eq!(text.len(), 65536);
        assert!(validate("pi", &text).is_ok());
        assert_eq!(
            validate("pi", &(text.clone() + "x")).unwrap_err()["code"],
            "too_large"
        );
        for source in ["pi", "codex", "cc101"] {
            for bad in ["/new", " !pwd", "@file", ">output", "\0"] {
                assert!(validate(source, bad).is_err())
            }
            assert!(validate(source, "--help").is_ok());
            assert!(validate(source, "说明 --shell 和 --no-mac").is_ok());
        }
        for bad in ["--shell", "--no-mac"] {
            assert_eq!(
                validate("cc101", bad).unwrap_err()["code"],
                "command_prompt"
            )
        }
        let v = layout("/bin/zsh", "test", dir, "pi", &text, &guard);
        assert_eq!(v["focus"], false);
        assert!(v.get("tab_id").is_none());
        let argv = v["root"]["command"].as_array().unwrap();
        assert!(!v["root"]["command"].to_string().contains('界'));
        // The zsh function is the only possible target. No user startup files,
        // tools, external calls, terminal input, or content written to stdout.
        fs::write(
            home.path().join(".zshrc"),
            r#"pi() {
            [[ $# == 2 && $1 == -- && -z ${MUYUN_FIRST+x} ]] || exit 93
            local LC_ALL=C
            [[ ${#2} == 65536 ]] || exit 94
            exit 0
        }"#,
        )
        .unwrap();
        let mut cmd = std::process::Command::new("/bin/zsh");
        cmd.env_clear()
            .env("HOME", dir)
            .env("ZDOTDIR", dir)
            .env("PATH", "/nonexistent")
            .args(argv[1..].iter().map(|v| v.as_str().unwrap()));
        for (key, value) in v["root"]["env"].as_object().unwrap() {
            cmd.env(key, value.as_str().unwrap());
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "zsh status {:?}", out.status.code());
    }
}
