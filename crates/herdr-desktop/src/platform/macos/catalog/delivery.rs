//! Desktop write boundary. Only the trusted reader supplies session identity;
//! WebKit supplies a current view ticket, a click ID and plain text.
use super::super::{files::attachments::Resolver, service::Delivery};
use super::submission::{Drafts, Intent};
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::SyncSender,
        Arc, Mutex,
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

fn unavailable() -> Value {
    error("unavailable")
}
fn stale() -> Value {
    error("binding_stale")
}
fn failed() -> Value {
    error("resume_failed")
}
pub(super) fn dialog_reason(v: &Value) -> Option<&str> {
    v["reason"]
        .as_str()
        .filter(|s| matches!(*s, "needs_credits" | "unexpected_dialog"))
}
// Only first-message diagnostics use these machine codes. In particular
// never pass the service's message, token, IDs or an arbitrary reason to WK.
fn first_reason(body: &Value) -> &str {
    match body.get("reason").unwrap_or(&body["code"]).as_str() {
        Some(
            s @ ("binding_stale"
            | "screen_changing"
            | "blocked"
            | "agent_working"
            | "composer_unrecognized"
            | "terminal_draft"
            | "duplicate_request"
            | "unsupported_type"
            | "unsupported"
            | "unavailable"
            | "status_unknown"),
        ) => s,
        _ => "unavailable",
    }
}

fn uncertain() -> Value {
    json!({"status":"uncertain"})
}

// Same explicit session and config directory as Launch::helper, never inherit
// socket overrides. No command line, shell, logging or generic API bridge.
fn socket(launch: &Launch) -> Option<PathBuf> {
    #[cfg(test)]
    if launch.session.as_deref() == Some("desktop-probe-synthetic") {
        return Some(launch.program.with_file_name("test.sock"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let mut root = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    if !root.is_absolute() {
        return None;
    }
    root.push(if cfg!(debug_assertions) {
        "herdr-dev"
    } else {
        "herdr"
    });
    if let Some(name) = launch.session.as_deref().filter(|n| *n != "default") {
        root.push("sessions");
        root.push(name);
    }
    Some(root.join("herdr.sock"))
}

pub(super) fn call(launch: &Launch, method: &str, params: Value) -> Response {
    let stream =
        UnixStream::connect(socket(launch).ok_or_else(unavailable)?).map_err(|_| unavailable())?;
    exchange(stream, method, params)
}
// The Codex first-image path may need to wait for its startup chooser.
// The service caps deadlines at 15 s; reserve 2 s more for the reply.
pub(super) fn first_budget(params: &Value) -> Duration {
    if params["source"] == "codex"
        && params["attachments"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    {
        Duration::from_secs(14)
    } else {
        Duration::from_secs(10)
    }
}

fn exchange(mut stream: UnixStream, method: &str, params: Value) -> Response {
    let write = matches!(
        method,
        "transcript.submit" | "transcript.submit_v2" | "transcript.submit_first"
    );
    let wait = if matches!(
        method,
        "transcript.suggestion" | "transcript.prediction" | "transcript.prediction_settings"
    ) {
        Duration::from_millis(2200)
    } else if matches!(
        method,
        "transcript.refresh_controls"
            | "transcript.refresh_source_controls"
            | "transcript.source_controls"
    ) {
        Duration::from_secs(15)
    } else if method == "transcript.submit_first" {
        first_budget(&params) + Duration::from_secs(2)
    } else if method == "transcript.controls" {
        Duration::from_secs(4)
    } else if method == "transcript.capabilities" {
        Duration::from_millis(500)
    } else {
        Duration::from_secs(12)
    };
    stream
        .set_write_timeout(Some(wait))
        .map_err(|_| unavailable())?;
    stream
        .set_read_timeout(Some(wait))
        .map_err(|_| unavailable())?;
    let mut request = serde_json::to_vec(&json!({"id":"desktop","method":method,"params":params}))
        .map_err(|_| unavailable())?;
    request.push(b'\n');
    // Once any bytes might have reached the server, a lost or malformed
    // receipt is not a negative acknowledgement. Never retry this operation.
    let read_reply = || -> Option<Value> {
        stream.write_all(&request).ok()?;
        let mut line = Vec::new();
        let max = if matches!(
            method,
            "transcript.controls"
                | "transcript.control"
                | "transcript.slash"
                | "transcript.source_controls"
                | "transcript.refresh_controls"
                | "transcript.refresh_source_controls"
                | "workspace.move_block"
                | "worktree.list"
        ) {
            2 * 1024 * 1024
        } else {
            65536
        };
        BufReader::new(stream.take(max))
            .read_until(b'\n', &mut line)
            .ok()?;
        let v: Value = serde_json::from_slice(&line).ok()?;
        (v["id"] == "desktop").then_some(v)
    };
    let reply = read_reply().unwrap_or(Value::Null);
    if method == "transcript.submit_first"
        && reply.get("error").is_some()
        && reply.get("result").is_some()
    {
        return Ok(uncertain());
    }
    if method == "history.resume_background" && reply.is_null() {
        return Err(error("resume_timeout"));
    }
    if method == "transcript.end" {
        // A lost/malformed receipt or a duplicate can follow a real close.
        // Only a definite pre-close refusal permits draft rollback.
        return match reply["error"]["code"].as_str() {
            Some(
                code @ ("conflict"
                | "needs_confirm"
                | "binding_stale"
                | "history_launch_failed"
                | "unsupported"
                | "denied"
                | "unavailable"
                | "not_found"
                | "busy"),
            ) => Err(error(code)),
            Some("still_exiting") => Ok(json!({"ok":true,"exiting":true})),
            None if reply["result"]["type"] == "ok" && reply.get("error").is_none() => {
                Ok(json!({"ok":true}))
            }
            _ => Err(error("timeout")),
        };
    }
    if let Some(code) = reply["error"]["code"].as_str() {
        if method == "history.resume_background" {
            return Err(resume_error(&reply["error"], code));
        }
        let mut response = match code {
            "duplicate_request"
                if write || matches!(method, "transcript.control" | "transcript.answer") =>
            {
                Ok(uncertain())
            }
            "timeout" if method == "transcript.control" && params["action"] == "set" => {
                Ok(uncertain())
            }
            "terminal_draft" if method == "transcript.control" && params["action"] == "set" => {
                Err(error(code))
            }
            "unsupported" if method == "transcript.control" && params["action"] == "set" => {
                let mut issue = error(code);
                if let Some(reason) = dialog_reason(&reply["error"]) {
                    issue["reason"] = reason.into()
                }
                Err(issue)
            }
            "needs_confirm"
                if method == "transcript.control"
                    && params["action"] == "set"
                    && params["model"].is_string()
                    && reply["error"]["reason"] == "rereads_history" =>
            {
                let mut e = error(code);
                e["reason"] = "rereads_history".into();
                Err(e)
            }
            "attachment_failed"
                if matches!(method, "transcript.submit_v2" | "transcript.submit_first")
                    && params["attachments"]
                        .as_array()
                        .is_some_and(|v| !v.is_empty())
                    && reply.get("result").is_none() =>
            {
                let mut issue = error(code);
                if reply["error"]["residue"] == true {
                    issue["residue"] = true.into();
                }
                Err(issue)
            }
            "terminal_draft" if method == "transcript.submit_v2" => {
                let mut issue = error(code);
                if reply["error"]["clearable"] == true {
                    if let Ok(token) = string(&reply["error"], "draft_token", 4096) {
                        issue["draft_token"] = token.into()
                    }
                }
                Err(issue)
            }
            "agent_working"
            | "composer_unrecognized"
            | "screen_changing"
            | "status_unknown"
            | "needs_confirm"
            | "needs_full_body"
            | "read_only"
            | "queue_gone"
            | "prompt_changed"
            | "option_gone"
            | "attachment_expired"
            | "unsupported_type"
            | "name_invalid"
            | "conflict"
            | "denied"
            | "too_large"
            | "first_message_requires_terminal" => Err(error(code)),
            "dirty_worktree_requires_force" => Err(error("worktree_dirty")),
            "workspace_not_found" => Err(error(code)),
            "worktree_not_found" => Err(error("not_found")),
            "workspace_group_close_required" => Err(error("needs_confirm")),
            "workspace_move_block_failed"
            | "worktree_busy"
            | "worktree_operation_in_progress"
            | "worktree_create_failed" => Err(error("conflict")),
            "start_failed" | "start_unknown" | "original_folder_missing" | "duplicate_request"
                if method == "transcript.start" =>
            {
                Err(error(code))
            }
            "pane_not_found" | "layout_apply_failed" if !write => Err(error(code)),
            "blocked" | "busy" | "unsupported" | "timeout" | "binding_stale" | "unavailable" => {
                Err(error(code))
            }
            _ if write || method == "transcript.answer" => Ok(uncertain()),
            _ => Err(unavailable()),
        };
        if method == "transcript.submit_first" {
            let (Ok(issue) | Err(issue)) = &mut response;
            // Only a complete, unsubmitted Codex composer can supersede the
            // new-session draft. A residue flag alone never proves this.
            let verified = code == "attachment_failed"
                && issue["code"] == code
                && issue["residue"] == true
                && params["source"] == "codex"
                && reply["error"]["reason"] == "first_draft_verified";
            issue["reason"] = if verified {
                "first_draft_verified"
            } else {
                first_reason(&reply["error"])
            }
            .into();
        }
        return response;
    }
    let result = &reply["result"];
    if method == "transcript.submit_first" {
        return Ok(
            if result["type"] == "transcript_submitted"
                && result["status"] == "written"
                && result["delivery"] == "now"
            {
                json!({"status":"written"})
            } else {
                uncertain()
            },
        );
    }
    if write {
        return Ok(match (result["type"].as_str(), result["status"].as_str()) {
            (Some("transcript_submitted"), Some(status @ ("written" | "queued"))) => {
                if method == "transcript.submit_v2" {
                    match result["delivery"].as_str() {
                        Some(how @ ("now" | "queue" | "steer"))
                            if how == params["delivery"] || how == "now" && status == "written" =>
                        {
                            json!({"status":status,"delivery":how})
                        }
                        _ => uncertain(),
                    }
                } else {
                    json!({"status":status})
                }
            }
            _ => uncertain(),
        });
    }
    if matches!(method, "transcript.control" | "transcript.answer") && !result.is_object() {
        return Ok(uncertain());
    }
    result
        .is_object()
        .then(|| result.clone())
        .ok_or_else(unavailable)
}

// Never pass through arbitrary server text, paths or IDs. The first pane
// stays internal until a fresh reader snapshot maps it to a public session.
fn resume_error(body: &Value, code: &str) -> Value {
    match code {
        "history_stale" if body["reason"] == "original_folder_missing" => {
            error("original_folder_missing")
        }
        "history_identity_pending" => {
            let mut result = error(code);
            if let Some(ids) = body["candidate_pane_ids"]
                .as_array()
                .filter(|a| !a.is_empty())
            {
                result["candidateCount"] = ids.len().into();
                if let Some(id) = ids[0].as_str().filter(|s| !s.is_empty() && s.len() <= 256) {
                    result["firstPane"] = id.into();
                }
            }
            result
        }
        "history_ambiguous"
        | "still_exiting"
        | "history_stale"
        | "history_unavailable"
        | "workspace_not_found"
        | "history_launch_failed"
        | "unsupported_shell"
        | "cc101_launcher_unavailable"
        | "busy"
        | "blocked"
        | "unsupported"
        | "first_message_requires_terminal" => error(code),
        "binding_stale" => error("history_stale"),
        "duplicate_request" => error("resume_duplicate"),
        "timeout" => error("resume_timeout"),
        "unavailable" => error("history_unavailable"),
        _ => failed(),
    }
}
fn public_error(mut issue: Value, source: &str, live: &Live) -> Value {
    let Some(pane) = issue.as_object_mut().and_then(|m| m.remove("firstPane")) else {
        return issue;
    };
    // Pending IDs are pinned to a particular terminal; never jump to a
    // title match, another candidate or the historical session being sent.
    let mut rows = live.agents.iter().filter(|r| {
        r["source"] == source
            && r["live"] == true
            && r["provisional"] == true
            && r["id"]
                .as_str()
                .and_then(|id| live.terminal_only.get(id))
                .is_some_and(|b| b["pane_id"] == pane && b["workspace_id"] == r["projectId"])
    });
    if let Some(row) = rows.next() {
        if rows.next().is_none() {
            issue["terminalSessionId"] = row["id"].clone()
        }
    }
    issue
}

struct Action {
    closed: Option<ending::Closed>,
    session: Value,
    original: Option<Value>,
    catalog: Catalog,
    client: String,
    intent: Intent,
    ticket: String,
    drafts: Drafts,
    serial: u64,
    page: u64,
    current: Arc<AtomicU64>,
    deadline: Instant,
    expires: u64,
}
impl Action {
    fn check(&self) -> Result<(), Value> {
        if self.current.load(Ordering::Acquire) != self.page {
            return Err(stale());
        }
        if Instant::now() >= self.deadline {
            return Err(error("timeout"));
        }
        Ok(())
    }
    fn execute(&mut self) -> Response {
        let launch = self.catalog.launch.clone().ok_or_else(unavailable)?;
        let methods = Methods::query(&launch);
        let method = self.intent.method(&methods)?;
        self.check()?;
        let id = string(&self.session, "id", 256)?;
        let workspace = string(&self.session, "projectId", 256)?;
        let source = string(&self.session, "source", 32)?;
        let mut params = json!({"session_id":id,"workspace_id":workspace,"client_id":self.client,"expires_at_ms":self.expires});
        let resume = self.original.is_none();
        let pane = if let Some(original) = &self.original {
            original["pane_id"].clone()
        } else {
            let _guard = ending::Guard::acquire(id)?;
            if self.closed.as_ref().is_some_and(|c| !c.matches(self.page)) {
                return Err(stale());
            }
            let mut request = params.clone();
            request["source"] = source.into();
            let opened = match call(&launch, "history.resume_background", request) {
                Ok(v) => v,
                Err(issue) => {
                    if issue["firstPane"].is_string()
                        && self.check().is_ok()
                        && self.catalog.connect().is_ok()
                    {
                        let _ = self.catalog.agents();
                    }
                    return Err(public_error(issue, source, &self.catalog.live));
                }
            };
            if opened["type"] != "history_opened"
                || opened["workspace_id"] != workspace
                || !matches!(opened["disposition"].as_str(), Some("created" | "existing"))
                || string(&opened, "pane_id", 256).is_err()
            {
                return Err(failed());
            }
            if let Some(c) = &self.closed {
                c.consume();
            }
            opened["pane_id"].clone()
        };
        // Use a separate short-lived reader so waiting for a restored agent
        // never blocks navigation, the visible transcript or the terminal.
        self.check()?;
        self.catalog.connect().map_err(|_| {
            if resume {
                error("history_unavailable")
            } else {
                unavailable()
            }
        })?;
        // agents.list starts provider lookups asynchronously. Never treat its
        // provisional first frame as a verified or permanently missing binding.
        let live_until = Instant::now() + Duration::from_secs(3);
        loop {
            self.check().map_err(|e| {
                if resume && e["code"] == "timeout" {
                    error("resume_timeout")
                } else {
                    e
                }
            })?;
            self.catalog.events.clear();
            self.catalog.agents().map_err(|_| {
                if resume {
                    error("history_unavailable")
                } else {
                    stale()
                }
            })?;
            if let Some(b) = self.catalog.bound(id) {
                if b["workspace_id"] != workspace
                    || b["pane_id"] != pane
                    || self
                        .original
                        .as_ref()
                        .is_some_and(|old| old["terminal_id"] != b["terminal_id"])
                {
                    return Err(stale());
                }
                params["terminal_id"] = b["terminal_id"].clone();
                break;
            }
            if !resume && Instant::now() >= live_until {
                return Err(stale());
            }
            thread::sleep(Duration::from_millis(if resume { 180 } else { 60 }))
        }
        self.check()?;
        params["pane_id"] = pane;
        let target = controls::target(&params)?;
        self.intent.verify(&launch, &methods, &target)?;
        self.check()?;
        self.intent.apply(&mut params, method)?;
        call(&launch, method, params).map_err(|e| {
            self.drafts
                .reject(self.serial, &self.ticket, self.original.as_ref(), e)
        })
    }
}

#[derive(Default)]
struct Book {
    receipts: HashMap<(String, String), Instant>,
    active: HashSet<String>,
}

#[derive(Default)]
pub struct Submissions(Arc<Mutex<Book>>, Drafts, Resolver);
impl Submissions {
    pub fn new(resolver: Resolver) -> Self {
        // Only receipt IDs and in-flight session ownership are shared. Draft
        // receipts, upload tickets and reader bindings stay window-local.
        static BOOK: std::sync::LazyLock<Arc<Mutex<Book>>> =
            std::sync::LazyLock::new(Default::default);
        Self(BOOK.clone(), Default::default(), resolver)
    }
    pub fn start(
        &self,
        catalog: &Catalog,
        job: &Job,
        current: Arc<AtomicU64>,
        out: SyncSender<Delivery>,
    ) -> Result<(), Value> {
        let p = &job.params;
        let id = string(p, "sessionId", 256)?;
        let view = catalog
            .view
            .as_ref()
            .filter(|v| v.id == id && v.public_binding == p["binding"])
            .ok_or_else(stale)?;
        let client = string(p, "clientId", 128)?;
        let intent = Intent::parse(p, self.2.resolve(&p["attachments"])?)?;
        let original = catalog.bound(id).cloned();
        if view.session["provisional"] == true
            || (original.is_none() && view.session["live"] != false)
        {
            return Err(stale());
        }
        let mut check = Catalog::new(Roots::default(), catalog.launch.clone());
        check.tree = catalog.tree.clone();
        let now = Instant::now();
        let (page, serial) = (job.page, job.id);
        let closed = catalog
            .recently_closed
            .get(id)
            .filter(|c| c.matches(page))
            .cloned();
        if view.binding.is_empty() && (closed.is_none() || original.is_some()) {
            return Err(stale());
        }
        // A restored CLI may need most of ten seconds just to prove its identity.
        let budget_ms = if original.is_none() { 14_000 } else { 10_000 };
        let mut action = Action {
            closed,
            session: view.session.clone(),
            original,
            catalog: check,
            client: client.into(),
            intent,
            ticket: view.public_binding.clone(),
            drafts: self.1.clone(),
            serial,
            page,
            current,
            deadline: now + Duration::from_millis(budget_ms),
            expires: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| unavailable())?
                .as_millis() as u64
                + budget_ms,
        };
        let key = (id.to_owned(), client.to_owned());
        let mut book = self.0.lock().expect("desktop receipts");
        book.receipts.retain(|_, t| *t > now);
        if book.receipts.contains_key(&key) {
            return Err(error("duplicate_request"));
        }
        if book.receipts.len() >= 4096 || book.active.len() >= 8 || book.active.contains(id) {
            return Err(error("busy"));
        }
        action.intent.token = self.1.reserve(
            serial,
            &action.ticket,
            action.original.as_ref(),
            action.intent.clear,
        )?;
        book.receipts
            .insert(key.clone(), now + Duration::from_secs(600));
        let receipts = self.0.clone();
        let session = id.to_owned();
        let refresh = view.panel.queue_refresh.clone();
        thread::Builder::new()
            .name("desktop-submit".into())
            .spawn(move || {
                let result = action.execute();
                receipts
                    .lock()
                    .expect("desktop receipts")
                    .active
                    .remove(&session);
                refresh.received(&result);
                let _ = out.send(Delivery::Reply(page, serial, result));
                super::super::wake();
            })
            .map_err(|_| {
                book.receipts.remove(&key);
                unavailable()
            })?;
        book.active.insert(id.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_confirmed_existing_image_failures_can_restore_the_draft() {
        for (with_image, residue) in [
            (true, json!(true)),
            (true, json!(false)),
            (true, json!("private")),
            (false, json!(true)),
        ] {
            let (client, mut peer) = UnixStream::pair().unwrap();
            let reply = json!({"id":"desktop","error":{"code":"attachment_failed","residue":residue,"message":"private","path":"private"}});
            writeln!(peer, "{reply}").unwrap();
            let params = if with_image {
                json!({"attachments":[{}]})
            } else {
                json!({})
            };
            let outcome = exchange(client, "transcript.submit_v2", params);
            if with_image {
                let issue = outcome.unwrap_err();
                assert_eq!(issue["code"], "attachment_failed");
                assert_eq!(issue.get("residue").is_some(), residue == true);
                assert!(!issue.to_string().contains("private"));
            } else {
                assert_eq!(outcome.unwrap(), uncertain());
            }
        }
    }
    #[test]
    fn only_codex_first_images_have_the_longer_deadline() {
        for (source, files, seconds) in [
            ("codex", json!([{}]), 14),
            ("codex", json!([]), 10),
            ("cc101", json!([{}]), 10),
            ("pi", json!([{}]), 10),
        ] {
            let params = json!({"source":source, "attachments":files});
            assert_eq!(first_budget(&params), Duration::from_secs(seconds));
        }
    }

    #[test]
    fn first_draft_requires_explicit_full_evidence_and_no_success_payload() {
        for (source, residue, reason, valid) in [
            ("codex", json!(true), "first_draft_verified", true),
            ("codex", json!(false), "first_draft_verified", false),
            ("codex", json!("true"), "first_draft_verified", false),
            ("codex", json!(true), "private", false),
            ("pi", json!(true), "first_draft_verified", false),
        ] {
            let (client, mut peer) = UnixStream::pair().unwrap();
            let reply = json!({"id":"desktop","error":{"code":"attachment_failed","residue":residue,"reason":reason,"message":"private"}});
            writeln!(peer, "{reply}").unwrap();
            let params = json!({"source":source,"attachments":[{}]});
            let issue = exchange(client, "transcript.submit_first", params.clone()).unwrap_err();
            assert_eq!(issue["reason"] == "first_draft_verified", valid);
            assert_eq!(issue["residue"] == true, residue == true);
            assert!(!issue.to_string().contains("private"));
            let (client, mut peer) = UnixStream::pair().unwrap();
            let mut mixed = reply;
            mixed["result"] = json!({"status":"written"});
            writeln!(peer, "{mixed}").unwrap();
            let r = exchange(client, "transcript.submit_first", params).unwrap();
            assert_eq!(r["status"], "uncertain");
            assert_ne!(r["reason"], "first_draft_verified");
        }
    }

    #[test]
    fn set_timeout_or_disconnect_cannot_claim_a_definite_non_write() {
        for reply in [
            json!({"id":"desktop","error":{"code":"timeout"}}),
            Value::Null,
        ] {
            let (client, mut peer) = UnixStream::pair().unwrap();
            let server = std::thread::spawn(move || {
                let mut line = String::new();
                BufReader::new(&peer).read_line(&mut line).unwrap();
                assert!(line.contains("transcript.control"));
                if !reply.is_null() {
                    writeln!(peer, "{reply}").unwrap();
                }
            });
            assert_eq!(
                exchange(
                    client,
                    "transcript.control",
                    json!({"action":"set","model":"x"})
                )
                .unwrap(),
                uncertain()
            );
            server.join().unwrap();
        }
    }
    #[test]
    fn only_explicit_end_refusals_allow_draft_rollback() {
        for (body, code) in [
            (json!({"result":{"type":"ok"}}), "ok"),
            (json!({"error":{"code":"conflict"}}), "conflict"),
            (json!({"error":{"code":"still_exiting"}}), "still_exiting"),
            (
                json!({"error":{"code":"history_launch_failed"}}),
                "history_launch_failed",
            ),
            (json!({"error":{"code":"duplicate_request"}}), "timeout"),
            (json!({"result":{"type":"other"}}), "timeout"),
            (json!({}), "timeout"),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let mut reply = body;
            reply["id"] = "desktop".into();
            writeln!(server, "{reply}").unwrap();
            match exchange(client, "transcript.end", json!({})) {
                Ok(v) if code == "still_exiting" => {
                    assert_eq!(v, json!({"ok":true,"exiting":true}))
                }
                Ok(v) => {
                    assert_eq!(code, "ok");
                    assert_eq!(v, json!({"ok":true}));
                }
                Err(e) => assert_eq!(e["code"], code),
            }
        }
    }
    #[test]
    fn first_diagnostic_is_a_machine_code_not_server_text() {
        for (code, reason, expected) in [
            ("binding_stale", None, "binding_stale"),
            ("binding_stale", Some("blocked"), "blocked"),
            ("binding_stale", Some("private"), "unavailable"),
            ("duplicate_request", None, "duplicate_request"),
            ("private", None, "unavailable"),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let mut body = json!({"code":code,"message":"private","terminal_id":"private"});
            if let Some(reason) = reason {
                body["reason"] = reason.into()
            }
            writeln!(server, "{}", json!({"id":"desktop","error":body})).unwrap();
            let (Ok(issue) | Err(issue)) = exchange(client, "transcript.submit_first", json!({}));
            assert_eq!(issue["reason"], expected);
            assert!(!issue.to_string().contains("private"));
        }
    }
    #[test]
    fn only_an_immediate_verified_first_receipt_can_finish_creation() {
        for (reply, expected) in [
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","delivery":"now","status":"written"}}),
                "written",
            ),
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","delivery":"queue","status":"written"}}),
                "uncertain",
            ),
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","delivery":"now","status":"queued"}}),
                "uncertain",
            ),
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","status":"written"}}),
                "uncertain",
            ),
            (
                json!({"id":"desktop","error":{"code":"duplicate_request"}}),
                "uncertain",
            ),
            (Value::Null, "uncertain"),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            writeln!(server, "{reply}").unwrap();
            let r = exchange(client, "transcript.submit_first", json!({})).unwrap();
            assert_eq!(r["status"], expected);
        }
    }
    #[test]
    fn missing_folder_uses_only_the_machine_reason() {
        let body = json!({"reason":"original_folder_missing","message":"private"});
        assert_eq!(
            resume_error(&body, "history_stale"),
            error("original_folder_missing")
        );
        assert_eq!(
            resume_error(
                &json!({"message":"original_folder_missing"}),
                "history_stale"
            ),
            error("history_stale")
        );
    }
    #[test]
    fn resume_conflicts_only_link_the_first_verified_pane_and_hide_internal_ids() {
        let mut live = Live::default();
        let row = json!({"id":"temporary","live":true,"projectId":"p","source":"cc101","provisional":true});
        let b = json!({"session_id":"temporary","workspace_id":"p","pane_id":"hidden-pane","terminal_id":"hidden-terminal"});
        live.update(
            &json!({"agents":[row],"terminal_bindings":[b]}),
            &mut vec![],
        );
        let issue = |ids: Value, source: &str| {
            public_error(
                resume_error(
                    &json!({"candidate_pane_ids":ids,"message":"hidden-message"}),
                    "history_identity_pending",
                ),
                source,
                &live,
            )
        };
        for ids in [json!(["hidden-pane"]), json!(["hidden-pane", "other"])] {
            let e = issue(ids.clone(), "cc101");
            assert_eq!(e["terminalSessionId"], "temporary");
            assert_eq!(e["candidateCount"], ids.as_array().unwrap().len());
            assert!(!e.to_string().contains("hidden"));
        }
        for ids in [
            Value::Null,
            json!([]),
            json!(["gone", "hidden-pane"]),
            json!([null, "hidden-pane"]),
        ] {
            assert!(issue(ids, "cc101")["terminalSessionId"].is_null());
        }
        assert!(issue(json!(["hidden-pane"]), "pi")["terminalSessionId"].is_null());
        assert_eq!(
            resume_error(
                &json!({"candidate_pane_ids":["hidden-pane"]}),
                "history_ambiguous"
            ),
            error("history_ambiguous")
        );
        assert_eq!(resume_error(&Value::Null, "unknown"), failed());
        assert_eq!(
            resume_error(&Value::Null, "binding_stale"),
            error("history_stale")
        );
    }
    #[test]
    fn submit_never_guesses_delivery_when_the_receipt_is_lost_or_invalid() {
        for (receipt, expected) in [
            (Value::Null, "uncertain"),
            (
                json!({"id":"desktop","error":{"code":"duplicate_request"}}),
                "uncertain",
            ),
            (
                json!({"id":"other","result":{"type":"transcript_submitted","status":"written"}}),
                "uncertain",
            ),
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","status":"queued"}}),
                "queued",
            ),
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","status":"written"}}),
                "written",
            ),
            (
                json!({"id":"desktop","result":{"type":"transcript_submitted","status":"unknown"}}),
                "uncertain",
            ),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let peer = thread::spawn(move || {
                let mut line = String::new();
                BufReader::new(&server).read_line(&mut line).unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(&line).unwrap()["method"],
                    "transcript.submit"
                );
                if receipt.is_object() {
                    writeln!(server, "{receipt}").unwrap()
                }
            });
            let result = exchange(client, "transcript.submit", json!({})).unwrap();
            assert_eq!(result["status"], expected);
            peer.join().unwrap()
        }
    }
    #[test]
    fn only_verified_dialog_reasons_survive_rejection_and_uncertainty() {
        for reason in ["needs_credits", "unexpected_dialog", "other"] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let raw = json!({"id":"desktop","error":{"code":"unsupported","message":"private","reason":reason}});
            writeln!(server, "{raw}").unwrap();
            let result = exchange(
                client,
                "transcript.control",
                json!({"action":"set","model":"a"}),
            )
            .unwrap_err();
            assert_eq!(result["code"], "unsupported");
            assert_eq!(result["reason"] == reason, reason != "other");
            assert!(!result.to_string().contains("private"));
            let uncertain =
                json!({"type":"transcript_control","status":"uncertain","reason":reason});
            assert_eq!(dialog_reason(&uncertain).is_some(), reason != "other");
        }
    }
    #[test]
    fn history_confirmation_only_for_the_requested_model() {
        for (key, reason, exposed) in [
            ("model", "rereads_history", true),
            ("mode", "rereads_history", false),
            ("model", "private", false),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let v = json!({"id":"desktop","error":{"code":"needs_confirm","reason":reason,"message":"private"}});
            writeln!(server, "{v}").unwrap();
            let result = exchange(
                client,
                "transcript.control",
                json!({"action":"set",(key):"id"}),
            )
            .unwrap_err();
            assert_eq!(result["reason"] == "rereads_history", exposed);
            assert!(!result.to_string().contains("private"));
        }
        let controls = json!({"model":{"settable":true,"options":[{"id":"new"}]}});
        for confirm in [true, false] {
            let params = json!({"model":"new","confirm":confirm});
            let selected = actions::selections(&params, &controls, false).unwrap();
            assert_eq!(selected["confirm"] == true, confirm);
        }
    }
    #[test]
    fn v2_keeps_specific_prewrite_errors_but_redacts_arbitrary_server_text() {
        for code in [
            "agent_working",
            "terminal_draft",
            "composer_unrecognized",
            "screen_changing",
            "status_unknown",
            "blocked",
            "unsupported_type",
            "attachment_expired",
        ] {
            let (client, mut peer) = UnixStream::pair().unwrap();
            let issue = json!({"id":"desktop","error":{"code":code,"message":"private","clearable":true,"draft_token":"token","terminal_id":"private"}});
            writeln!(peer, "{issue}").unwrap();
            let e = exchange(client, "transcript.submit_v2", json!({})).unwrap_err();
            assert_eq!(e["code"], code);
            assert_eq!(e["draft_token"].is_string(), code == "terminal_draft");
            assert!(!e.to_string().contains("private"));
        }
        for result in [
            json!({"id":"desktop","error":{"code":"duplicate_request"}}),
            json!({"id":"desktop","result":{"type":"transcript_submitted","status":"written"}}),
        ] {
            let (client, mut peer) = UnixStream::pair().unwrap();
            writeln!(peer, "{result}").unwrap();
            assert_eq!(
                exchange(client, "transcript.submit_v2", json!({"delivery":"queue"})).unwrap(),
                uncertain()
            );
        }
    }
    #[test]
    fn a_click_is_reserved_only_after_validating_session_and_ticket() {
        let mut c = Catalog::new(Roots::default(), None);
        c.view = Some(View {
            id: "s".into(),
            session: json!({"id":"s","live":false}),
            binding: "internal".into(),
            public_binding: "ticket".into(),
            seq: 0,
            panel: Panel::default(),
        });
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        let page = Arc::new(AtomicU64::new(1));
        let submits = Submissions::new(Resolver::default());
        let mut job = Job {
            page: 1,
            id: 9,
            method: "session.send".into(),
            params: json!({"sessionId":"s","binding":"wrong","clientId":"test","text":"test","attachments":[]}),
        };
        let start = |job: &Job| submits.start(&c, job, page.clone(), tx.clone());
        assert_eq!(start(&job).unwrap_err()["code"], "binding_stale");
        job.params["binding"] = "ticket".into();
        job.params["text"] = "/command".into();
        assert_eq!(start(&job).unwrap_err()["code"], "unsupported");
        job.params["text"] = "test".into();
        start(&job).unwrap();
        assert_eq!(start(&job).unwrap_err()["code"], "duplicate_request");
        let other = Submissions::new(Resolver::default());
        assert_eq!(
            other.start(&c, &job, page.clone(), tx.clone()).unwrap_err()["code"],
            "duplicate_request"
        );
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(Delivery::Reply(1, 9, Err(_)))
        ));
    }
}
