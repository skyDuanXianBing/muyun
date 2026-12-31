//! One local stdio process. Never join a user thread or fall back to an
//! ordinary thread when the installed CLI lacks isolatedDynamicTools.
use super::policy;
use serde_json::{json, Value};
use std::{io, path::PathBuf, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

type Result<T> = io::Result<T>;
fn invalid() -> io::Error {
    io::Error::other("prediction unavailable")
}
fn require(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(invalid())
    }
}

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Result<Self> {
        let root = std::env::temp_dir().join(format!(
            "herdr-prediction-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| invalid())?
                .as_nanos()
        ));
        crate::platform::create_remote_private_dir(&root)?;
        let workspace = Self(root);
        crate::platform::create_remote_private_dir(&workspace.0.join("work"))?;
        Ok(workspace)
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub(super) struct Host {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    root: Workspace,
    number: u64,
    warm: Option<(String, String)>,
}
fn command(root: &Workspace, model: Option<&str>) -> Result<Command> {
    let home = std::env::home_dir().ok_or_else(invalid)?;
    let launcher = home.join(".agents/tools/codex-proxy/launch.sh");
    require(launcher.is_file())?;
    let mut cmd = Command::new(launcher);
    cmd.env_clear();
    for key in ["HOME", "PATH", "USER", "LOGNAME", "LANG", "TMPDIR"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.current_dir(root.0.join("work"))
        .args(["cli", "app-server", "--stdio", "--log-dir"])
        .arg(&root.0);
    if let Some(model) = model {
        cmd.args(["-c", &format!("model={}", serde_json::to_string(model)?)]);
    }
    for flag in [
        "shell_tool",
        "shell_snapshot",
        "unified_exec",
        "apps",
        "plugins",
        "hooks",
        "multi_agent_v2",
        "browser_use",
        "computer_use",
        "in_app_browser",
        "image_generation",
        "code_mode",
        "memories",
        "goals",
        "remote_plugin",
        "skill_mcp_dependency_install",
    ] {
        cmd.args(["--disable", flag]);
    }
    // App-server lacks exec's --ignore-user-config. Override every configured
    // MCP server too; an empty table alone can merge with existing entries.
    let config = home.join(".codex/config.toml");
    match std::fs::read_to_string(config) {
        Ok(raw) => {
            let opts: toml::Value = toml::from_str(&raw).map_err(|_| invalid())?;
            require(
                opts.get("model_provider")
                    .is_none_or(|v| v.as_str() == Some("openai")),
            )?;
            if let Some(servers) = opts.get("mcp_servers").and_then(toml::Value::as_table) {
                for name in servers.keys() {
                    require(
                        name.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)),
                    )?;
                    cmd.args(["-c", &format!("mcp_servers.\"{name}\".enabled=false")]);
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    for setting in [
        "approval_policy=\"never\"",
        "project_doc_max_bytes=0",
        "mcp_servers={}",
        "plugins={}",
        "skills.include_instructions=false",
        "include_environment_context=false",
        "include_apps_instructions=false",
        "include_collaboration_mode_instructions=false",
        "tools.update_plan.enabled=false",
        "model_reasoning_summary=\"none\"",
        "model_reasoning_effort=\"low\"",
        "service_tier=\"default\"",
        "web_search=\"disabled\"",
        "features.multi_agent=false",
        "sandbox_mode=\"read-only\"",
        "check_for_update_on_startup=false",
    ] {
        cmd.args(["-c", setting]);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    Ok(cmd)
}
fn accepted(v: &Value) -> bool {
    if v.get("id").is_some() || v.get("error").is_some() {
        return false;
    }
    match v["method"].as_str().unwrap_or("") {
        "item/started" | "item/completed" => matches!(
            v["params"]["item"]["type"].as_str(),
            Some("agentMessage" | "userMessage" | "reasoning")
        ),
        "thread/started"
        | "thread/status/changed"
        | "thread/readState/changed"
        | "thread/settings/updated"
        | "thread/tokenUsage/updated"
        | "turn/started"
        | "turn/completed"
        | "item/agentMessage/delta"
        | "item/reasoning/textDelta"
        | "item/reasoning/summaryTextDelta"
        | "item/reasoning/summaryPartAdded"
        | "account/updated"
        | "account/rateLimits/updated"
        | "app/list/updated"
        | "model/verification"
        | "model/safetyBuffering/updated"
        | "turn/moderationMetadata"
        | "thread/name/updated"
        | "thread/closed"
        | "remoteControl/status/changed" => true,
        _ => false,
    }
}
// Reuse the isolated stdio transport, not the prediction process. This
// discovery path neither starts a thread nor issues a turn.
pub(crate) fn codex_skills(cwd: &std::path::Path) -> Result<Value> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async{
        let mut h=Host::launch(None)?;
        let read=async {
            h.rpc("initialize",json!({"clientInfo":{"name":"herdr_skills","version":env!("CARGO_PKG_VERSION")}})).await?;
            h.send(json!({"method":"initialized","params":{}})).await?;
            let mut reply=h.rpc("skills/list",json!({"cwds":[cwd],"forceReload":true})).await?;
            let rows=reply["data"].as_array_mut().ok_or_else(invalid)?;
            require(rows.len()==1 && rows[0]["cwd"].as_str().map(std::path::Path::new)==Some(cwd) && rows[0]["errors"].as_array().is_some_and(Vec::is_empty))?;
            Ok(rows[0]["skills"].take())
        };
        let result=tokio::time::timeout(std::time::Duration::from_secs(3),read).await;
        h.close().await;
        result.map_err(|_|invalid())?
    })
}
impl Host {
    pub(super) fn start(model: &str) -> Result<Self> {
        Self::launch(Some(model))
    }
    fn launch(model: Option<&str>) -> Result<Self> {
        let root = Workspace::new()?;
        let mut child = command(&root, model)?.spawn()?;
        let input = child.stdin.take().ok_or_else(invalid)?;
        let output = BufReader::new(child.stdout.take().ok_or_else(invalid)?);
        Ok(Self {
            child,
            input,
            output,
            root,
            number: 0,
            warm: None,
        })
    }
    pub(super) async fn close(mut self) {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }
    async fn send(&mut self, v: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&v)?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await
    }
    async fn read(&mut self) -> Result<Value> {
        let mut bytes = Vec::new();
        (&mut self.output)
            .take(1024 * 1024)
            .read_until(b'\n', &mut bytes)
            .await?;
        require(bytes.ends_with(b"\n"))?;
        serde_json::from_slice(&bytes).map_err(|_| invalid())
    }
    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.number += 1;
        self.send(json!({"id":self.number,"method":method,"params":params}))
            .await?;
        loop {
            let mut v = self.read().await?;
            if v["id"] == self.number
                && v.get("error").is_none()
                && v.get("method").is_none()
                && v["result"].is_object()
            {
                return Ok(v["result"].take());
            }
            require(accepted(&v))?;
        }
    }
    pub(super) async fn prepare(&mut self, model: &str) -> Result<()> {
        if self.number == 0 {
            let init=self.rpc("initialize",json!({"clientInfo":{"name":"herdr_prediction","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}})).await?;
            // A version string (or an experimental schema alone) is not a
            // capability. Stop for review if native prediction is advertised.
            require(init["capabilities"]["thread/prediction/request"] != true)?;
            self.send(json!({"method":"initialized","params":{}}))
                .await?;
        }
        if self.warm.as_ref().is_some_and(|(m, _)| m == model) {
            return Ok(());
        }
        require(self.warm.is_none())?;
        let r=self.rpc("thread/start",json!({"model":model,"ephemeral":true,"cwd":self.root.0.join("work"),
            "baseInstructions":policy::INSTRUCTION,"developerInstructions":policy::DEVELOPER,
            "approvalPolicy":"never","sandbox":"read-only","isolatedDynamicTools":true,
            "dynamicTools":[],"allowProviderModelFallback":false,"environments":[],
            "serviceTier":"default","config":{"model_reasoning_effort":"low","model_reasoning_summary":"none","web_search":"disabled"}})).await?;
        require(
            r["isolatedDynamicTools"] == true
                && r["thread"]["ephemeral"] == true
                && r["thread"]["path"].is_null()
                && r["model"] == model
                && r["serviceTier"] == "default"
                && r["reasoningEffort"] == "low"
                && r["sandbox"]["type"] == "readOnly"
                && r["sandbox"]["networkAccess"] != true
                && r["approvalPolicy"] == "never"
                && r["instructionSources"].as_array().is_none_or(Vec::is_empty),
        )?;
        self.warm = Some((
            model.into(),
            r["thread"]["id"].as_str().ok_or_else(invalid)?.into(),
        ));
        Ok(())
    }
    pub(super) async fn predict(&mut self, context: Value) -> Result<super::outcome::Outcome> {
        let (model, thread) = self.warm.take().ok_or_else(invalid)?;
        let response=self.rpc("turn/start",json!({"threadId":thread,"input":[{"type":"text","text":policy::prompt(&context)}],
            "effort":"low","summary":"none","model":model,"serviceTierForTurn":"default","environments":[]})).await?;
        let turn = response["turn"]["id"].as_str().ok_or_else(invalid)?;
        let mut text = None;
        loop {
            let v = self.read().await?;
            require(accepted(&v))?;
            let p = &v["params"];
            if let Some(id) = p["threadId"].as_str() {
                require(id == thread)?;
            }
            if let Some(id) = p["turnId"].as_str() {
                require(id == turn)?;
            }
            match v["method"].as_str().unwrap_or("") {
                "item/completed" if p["item"]["type"] == "agentMessage" => {
                    require(p["threadId"] == thread && p["turnId"] == turn && text.is_none())?;
                    let raw = p["item"]["text"].as_str().ok_or_else(invalid)?;
                    require(raw.len() <= 4096)?;
                    text = Some(raw.to_owned());
                }
                "turn/completed" => {
                    require(
                        p["threadId"] == thread
                            && p["turn"]["id"] == turn
                            && p["turn"]["status"] == "completed"
                            && p["turn"]["error"].is_null()
                            && p["turn"]["items"].as_array().is_none_or(|items| {
                                items.iter().all(|item| {
                                    matches!(
                                        item["type"].as_str(),
                                        Some("userMessage" | "agentMessage" | "reasoning")
                                    )
                                })
                            }),
                    )?;
                    break;
                }
                _ => (),
            }
        }
        let end = self
            .rpc("thread/unsubscribe", json!({"threadId":thread}))
            .await?;
        require(end["status"] == "unsubscribed")?;
        Ok(policy::classify(
            text.as_deref().unwrap_or_default(),
            &context,
        ))
    }
}
#[test]
fn tool_attempt_ends_turn_before_later_valid_answer() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async{
        let root=Workspace::new().expect("private root");
        let mut child=Command::new("/bin/sh").args(["-c",r#"read -r request
printf '%s\n' '{"id":1,"result":{"turn":{"id":"t"}}}' '{"method":"item/started","params":{"item":{"type":"commandExecution"}}}' '{"method":"item/completed","params":{"threadId":"p","turnId":"t","item":{"type":"agentMessage","text":"not allowed"}}}' '{"method":"turn/completed","params":{"threadId":"p","turn":{"id":"t","status":"completed"}}}'
read -r next
printf '%s\n' '{"id":2,"result":{"status":"unsubscribed"}}'"#])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().expect("fixture");
        let input=child.stdin.take().expect("stdin");
        let output=BufReader::new(child.stdout.take().expect("stdout"));
        let mut h=Host{child,input,output,root,number:0,warm:Some(("test".into(),"p".into()))};
        assert!(h.predict(json!({})).await.is_err());
        assert_eq!(h.number,1);
        assert!(h.child.try_wait().expect("waiting").is_none());
        h.close().await;
    });
}
#[test]
fn tools_unknown_events_and_errors_are_terminal() {
    for kind in [
        "commandExecution",
        "webSearch",
        "mcpToolCall",
        "dynamicToolCall",
        "fileChange",
        "subAgentActivity",
        "error",
        "unknown",
    ] {
        for method in ["item/started", "item/completed"] {
            assert!(!accepted(
                &json!({"method":method,"params":{"item":{"type":kind}}})
            ));
        }
    }
    for method in [
        "item/commandExecution/outputDelta",
        "warning",
        "error",
        "model/rerouted",
        "hook/started",
    ] {
        assert!(!accepted(&json!({"method":method})));
    }
    assert!(!accepted(&json!({"method":"turn/started","id":3})));
}
