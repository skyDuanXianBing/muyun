//! Read a pending native call only on the background proof worker. A
//! previously completed or parallel call must never supply approval text.
use super::Proof;
use serde_json::Value;

impl Proof {
    pub(crate) fn pending_command(&self) -> Option<String> {
        if self.evidence.provider == "pi" {
            return None;
        }
        let bytes = self.native_tail().ok()?;
        if !bytes.ends_with(b"\n") {
            return None;
        }
        for row in bytes.rsplit(|b| *b == b'\n').filter(|v| !v.is_empty()) {
            let v: Value = serde_json::from_slice(row).ok()?;
            if self.evidence.provider == "codex" {
                let p = &v["payload"];
                match p["type"].as_str() {
                    Some("function_call") => {
                        let a: Value = serde_json::from_str(p["arguments"].as_str()?).ok()?;
                        let command = match p["name"].as_str()? {
                            "exec_command" => a["cmd"].as_str()?,
                            "shell_command" => a["command"].as_str()?,
                            _ => return None,
                        };
                        return Some(command.into());
                    }
                    Some(
                        "function_call_output"
                        | "task_complete"
                        | "task_started"
                        | "turn_aborted"
                        | "message"
                        | "user_message"
                        | "custom_tool_call",
                    ) => return None,
                    _ => continue,
                }
            }
            if v["isSidechain"] == true || !v["agentId"].is_null() {
                continue;
            }
            if v["type"] == "user" {
                return None;
            }
            if v["type"] != "assistant" {
                continue;
            }
            if v["sessionId"] != self.key.id {
                return None;
            }
            let mut calls = v["message"]["content"]
                .as_array()?
                .iter()
                .filter(|x| x["type"] == "tool_use");
            let call = calls.next()?;
            if calls.next().is_some() || call["name"] != "Bash" {
                return None;
            }
            return Some(call["input"]["command"].as_str()?.into());
        }
        None
    }
}
