//! Read-only task evidence from the active transcript branch. Never interpret
//! prose, shell output, prompt XML, or successful dispatch as task completion.
use super::digest;
use serde_json::{json, Value};
use std::collections::HashMap;

#[cfg(test)]
mod tests;
const LIMIT: usize = 128;
#[derive(Default)]
pub(super) struct Tasks {
    rows: Vec<Value>,
    calls: HashMap<String, Call>,
    version: u64,
}
enum Call {
    Claude(String, Value),
    Plan(Value),
}
fn text(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    let name = s
        .chars()
        .take(160)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!name.is_empty() && !name.chars().any(char::is_control)).then_some(name)
}
fn key(v: &Value) -> Option<String> {
    if let Some(n) = v.as_u64() {
        return Some(n.to_string());
    }
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .map(str::to_owned)
}
fn state(status: &str) -> (&'static str, Option<&'static str>) {
    match status {
        "running" | "in_progress" | "inProgress" | "async_launched" => ("running", None),
        "completed" | "done" => ("done", None),
        "failed" | "error" | "errored" => ("failed", None),
        "stopped" | "killed" | "cancelled" | "canceled" | "interrupted" | "shutdown" => {
            ("stopped", None)
        }
        "pending" | "pendingInit" => ("unknown", Some("待处理")),
        _ => ("unknown", None),
    }
}
fn status(v: &Value) -> &str {
    if let Some(s) = v.as_str() {
        return s;
    }
    // Codex rollout enums can carry a completion message as their payload.
    if let Some(m) = v.as_object().filter(|m| m.len() == 1) {
        return m.keys().next().map_or("unknown", String::as_str);
    }
    "unknown"
}
impl Tasks {
    pub(super) fn version(&self) -> u64 {
        self.version
    }
    pub(super) fn publish(&self, data: &mut Value) {
        if !self.rows.is_empty() {
            data["controls"]["can"]["tasks"] = true.into();
        }
        data["tasks"] = json!(self.rows);
    }
    fn remember(&mut self, id: &str, call: Call) {
        if !id.is_empty() && id.len() <= 256 && self.calls.len() < LIMIT {
            self.calls.insert(id.to_owned(), call);
        }
    }
    fn put(&mut self, id: &str, kind: &str, title: Option<String>, raw: &str, ts: Option<i64>) {
        let id = digest(&[kind.as_bytes(), id.as_bytes()]);
        let index = self.rows.iter().position(|t| t["id"] == id);
        if raw == "deleted" {
            if let Some(i) = index {
                self.rows.remove(i);
                self.version += 1;
            }
            return;
        }
        let (next, note) = state(raw);
        let old = index.map(|i| &self.rows[i]);
        let Some(title) = title.or_else(|| old.and_then(|v| text(&v["title"]))) else {
            return;
        };
        let mut row = json!({"id":id,"kind":kind,"title":title,"state":next});
        if let Some(note) = note {
            row["note"] = note.into();
        }
        if let Some(start) = old
            .and_then(|v| v["since"].as_i64())
            .or(ts.filter(|_| next == "running"))
        {
            row["since"] = start.into();
        }
        if matches!(next, "done" | "failed" | "stopped") {
            if let Some(end) = old
                .filter(|v| v["state"] == next)
                .and_then(|v| v["endedAt"].as_i64())
                .or(ts)
            {
                row["endedAt"] = end.into();
            }
        }
        if let Some(i) = index {
            if self.rows[i] == row {
                return;
            }
            self.rows[i] = row;
        } else if self.rows.len() < LIMIT {
            self.rows.push(row);
        } else {
            return;
        }
        self.version += 1;
    }
    fn snapshot(&mut self, items: &Value, source: &str) {
        let Some(items) = items.as_array().filter(|a| a.len() <= LIMIT) else {
            return;
        };
        let mut list = Self::default();
        for (i, item) in items.iter().enumerate() {
            let title = text(&item["subject"])
                .or_else(|| text(&item["step"]))
                .or_else(|| text(&item["content"]))
                .or_else(|| text(&item["text"]));
            let id = key(&item["id"]).unwrap_or_else(|| i.to_string());
            let raw = match item["done"].as_bool() {
                Some(true) => "completed",
                Some(false) => "pending",
                None => status(&item["status"]),
            };
            if raw != "deleted" && title.is_none() {
                return;
            }
            list.put(&format!("{source}:{id}"), "other", title, raw, None);
        }
        self.rows.retain(|v| v["kind"] != "other");
        self.rows
            .extend(list.rows.into_iter().take(LIMIT - self.rows.len()));
        self.version += 1;
    }
    pub(super) fn next_turn(&mut self) {
        let before = self.rows.len();
        self.rows
            .retain(|t| !matches!(t["state"].as_str(), Some("done" | "failed" | "stopped")));
        if self.rows.len() != before {
            self.version += 1;
        }
    }
    pub(super) fn pi(&mut self, row: &Value) {
        if row["type"] == "message" && row["message"]["role"] == "user" {
            self.next_turn();
        }
        if row["type"] == "custom" && row["customType"] == "rpiv-todo-state" {
            self.snapshot(&row["data"]["tasks"], "todo");
            return;
        }
        let m = &row["message"];
        if row["type"] != "message" || m["role"] != "toolResult" || m["isError"] == true {
            return;
        }
        if m["toolName"] == "todo" {
            let d = &m["details"];
            if d["tasks"].is_array() {
                self.snapshot(&d["tasks"], "todo");
            } else {
                self.snapshot(&d["todos"], "todo");
            }
        }
    }
    pub(super) fn claude(&mut self, row: &Value, ts: Option<i64>) {
        let body = &row["message"]["content"];
        if row["type"] == "user"
            && row["isMeta"] != true
            && (body.is_string()
                || body.as_array().is_some_and(|a| {
                    a.iter().any(|p| p["type"] == "text")
                        && !a.iter().any(|p| p["type"] == "tool_result")
                }))
        {
            self.next_turn();
        }
        for part in body.as_array().into_iter().flatten() {
            if row["type"] == "assistant" && part["type"] == "tool_use" {
                let Some(name) = part["name"].as_str().filter(|s| {
                    matches!(
                        *s,
                        "Bash"
                            | "Agent"
                            | "Task"
                            | "TaskCreate"
                            | "TaskUpdate"
                            | "TaskList"
                            | "TodoWrite"
                            | "TaskStop"
                    )
                }) else {
                    continue;
                };
                if let Some(id) = part["id"].as_str() {
                    let args = &part["input"];
                    let input = json!({"subject":text(&args["subject"]),
                        "description":text(&args["description"]), "taskId":key(&args["taskId"])});
                    self.remember(id, Call::Claude(name.into(), input));
                }
            }
            if row["type"] != "user" || part["type"] != "tool_result" {
                continue;
            }
            let Some(Call::Claude(name, args)) = self
                .calls
                .remove(part["tool_use_id"].as_str().unwrap_or_default())
            else {
                continue;
            };
            if part["is_error"] == true {
                continue;
            }
            let result = &row["toolUseResult"];
            match name.as_str() {
                "TaskCreate" => {
                    let task = &result["task"];
                    if let Some(id) = key(&task["id"]) {
                        self.put(
                            &format!("todo:{id}"),
                            "other",
                            text(&task["subject"]),
                            "pending",
                            ts,
                        );
                    }
                }
                "TaskUpdate" if result["success"] == true && args["taskId"] == result["taskId"] => {
                    if let Some(id) = key(&result["taskId"]) {
                        let title = result["updatedFields"]
                            .as_array()
                            .filter(|a| a.iter().any(|v| v == "subject"))
                            .and_then(|_| text(&args["subject"]));
                        let key = format!("todo:{id}");
                        if let Some(to) = result["statusChange"]["to"].as_str() {
                            self.put(&key, "other", title, to, ts);
                        } else if let Some(title) = title {
                            let id = digest(&[b"other", key.as_bytes()]);
                            if let Some(row) = self.rows.iter_mut().find(|v| v["id"] == id) {
                                row["title"] = title.into();
                                self.version += 1;
                            }
                        }
                    }
                }
                "TaskList" => self.snapshot(&result["tasks"], "todo"),
                "TodoWrite" => self.snapshot(&result["newTodos"], "todo"),
                "Agent" | "Task" | "Bash" => {
                    let k = if name == "Bash" { "command" } else { "agent" };
                    let id = key(&result["backgroundTaskId"]).or_else(|| key(&result["agentId"]));
                    if let Some(id) = id {
                        let raw = if result["backgroundTaskId"].is_string()
                            && result["status"].is_null()
                        {
                            "running"
                        } else {
                            status(&result["status"])
                        };
                        self.put(
                            &id,
                            k,
                            text(&args["description"]).or_else(|| {
                                Some(
                                    if k == "agent" {
                                        "子代理"
                                    } else {
                                        "后台命令"
                                    }
                                    .into(),
                                )
                            }),
                            raw,
                            ts,
                        );
                    }
                }
                "TaskStop" if result["success"] == true => {
                    if let Some(id) = key(&result["taskId"]) {
                        for k in ["command", "agent"] {
                            self.put(&id, k, None, "stopped", ts);
                        }
                    }
                }
                _ => (),
            }
        }
    }
    pub(super) fn codex(&mut self, item: &Value, ts: Option<i64>) {
        let call = item["call_id"].as_str().unwrap_or_default();
        match item["type"].as_str() {
            Some("plan_update" | "turn_plan_updated") => self.snapshot(&item["plan"], "plan"),
            Some("function_call") if item["name"] == "update_plan" => {
                if let Some(args) = item["arguments"]
                    .as_str()
                    .filter(|s| s.len() <= 65536)
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                {
                    if args["plan"].is_array() {
                        self.remember(call, Call::Plan(args["plan"].clone()));
                    }
                }
            }
            Some("function_call_output") => {
                if let Some(Call::Plan(plan)) = self.calls.remove(call) {
                    if item["is_error"] != true && item["output"] == "Plan updated" {
                        self.snapshot(&plan, "plan");
                    }
                }
            }
            Some("collab_agent_spawn_end") => {
                if let Some(id) = key(&item["new_agent_id"]) {
                    self.put(
                        &id,
                        "agent",
                        text(&item["new_agent_nickname"]).or_else(|| Some("子代理".into())),
                        status(&item["status"]),
                        ts,
                    );
                }
            }
            Some("collab_waiting_end" | "collabAgentToolCall" | "CollabAgentToolCall") => {
                let states = item["statuses"]
                    .as_object()
                    .or_else(|| item["agentsStates"].as_object());
                for (id, v) in states.into_iter().flatten().take(LIMIT) {
                    let raw = if v.get("status").is_some() {
                        &v["status"]
                    } else {
                        v
                    };
                    if !id.is_empty() && id.len() <= 256 {
                        let name = if item["tool"] == "spawnAgent" {
                            Some("子代理".into())
                        } else {
                            None
                        };
                        self.put(id, "agent", name, status(raw), ts);
                    }
                }
            }
            Some("exec_command_begin" | "exec_command_end")
                if !call.is_empty() && call.len() <= 256 =>
            {
                let start = item["type"] == "exec_command_begin";
                let title = key(&item["process_id"]).map(|_| "终端任务".to_string());
                let raw = if start {
                    if title.is_none() {
                        return;
                    }
                    "running"
                } else if item["status"] == "failed" {
                    "failed"
                } else if let Some(code) = item["exit_code"].as_i64() {
                    if code == 0 {
                        "done"
                    } else {
                        "failed"
                    }
                } else {
                    "unknown"
                };
                self.put(call, "command", title, raw, ts);
            }
            _ => (),
        }
    }
}
