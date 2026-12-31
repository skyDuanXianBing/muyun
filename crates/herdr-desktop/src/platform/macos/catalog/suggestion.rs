//! Only the open, visible, uniquely bound conversation polls the composer.
//! Dropping a view or changing its answer drops the receiver as well.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Hint {
    answer: Option<String>,
    due: Option<Instant>,
    pending: Option<Receiver<Value>>,
    current: Value,
}

fn token(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}
fn decode(reply: Value) -> Option<Value> {
    if !matches!(
        reply["type"].as_str(),
        Some("transcript_suggestion" | "transcript_prediction")
    ) {
        return None;
    }
    let hint = &reply["suggestion"];
    let id = token(&hint["id"])?;
    let text = hint["text"].as_str()?;
    if text.trim().is_empty() || text.len() > 2048 || text.chars().any(char::is_control) {
        return None;
    }
    Some(json!({"id":id,"text":text}))
}

impl Hint {
    pub(super) fn set_answer(&mut self, anchor: &Value) -> bool {
        let answer = token(anchor);
        if self.answer.as_deref() == answer {
            return false;
        }
        self.answer = answer.map(str::to_owned);
        self.clear().is_some()
    }
    fn clear(&mut self) -> Option<Value> {
        self.pending = None;
        self.due = None;
        self.changed(Value::Null)
    }
    fn changed(&mut self, next: Value) -> Option<Value> {
        if next == self.current {
            return None;
        }
        self.current = next.clone();
        Some(next)
    }
    fn poll(
        &mut self,
        launch: &Launch,
        target: &Value,
        now: Instant,
        codex: bool,
    ) -> Option<Value> {
        if !codex && self.answer.is_none() {
            return None;
        }
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Value::Null,
            };
            self.pending = None;
            return self.changed(result);
        }
        if self.due.is_some_and(|due| due > now) {
            return None;
        }
        self.due = Some(
            now + if codex {
                Duration::from_millis(400)
            } else {
                Duration::from_secs(1)
            },
        );
        let (tx, rx) = mpsc::sync_channel(1);
        let launch = launch.clone();
        let (method, params) = if codex {
            (
                "transcript.prediction",
                json!({"pane_id":target["pane_id"],"binding":{
                    "workspace_id":target["workspace_id"],"terminal_id":target["terminal_id"],
                    "session_id":target["session_id"],"answer_anchor":self.answer
                }}),
            )
        } else {
            let mut params = target.clone();
            params["answer_anchor"] = json!(self.answer);
            ("transcript.suggestion", params)
        };
        std::thread::Builder::new()
            .name("suggestion-read".into())
            .spawn(move || {
                let hint = delivery::call(&launch, method, params)
                    .ok()
                    .and_then(decode);
                let _ = tx.send(hint.unwrap_or_default());
            })
            .ok()?;
        self.pending = Some(rx);
        None
    }
}

impl Catalog {
    pub(super) fn prediction_settings(&mut self, p: &Value) -> Response {
        let launch = self.launch.as_ref().ok_or_else(|| error("unavailable"))?;
        Methods::query(launch).require("transcript.prediction_settings")?;
        let mut params = json!({});
        if let Some(v) = p.get("enabled") {
            params["enabled"] = v.as_bool().ok_or_else(|| error("unsupported"))?.into();
        }
        if p.get("model").is_some() {
            params["model"] = string(p, "model", 48)?.into();
        }
        let r = delivery::call(launch, "transcript.prediction_settings", params)?;
        if r["type"] != "transcript_prediction_settings" {
            return Err(error("unavailable"));
        }
        Ok(controls::fields(&r, &["enabled", "model", "available"]))
    }
    pub(super) fn poll_suggestion(&mut self, visible: bool) {
        let (Some(view), Some(launch)) = (&mut self.view, &self.launch) else {
            return;
        };
        let panel = &mut view.panel;
        let codex = view.session["source"] == "codex";
        if !panel.methods.has(if codex {
            "transcript.prediction"
        } else {
            "transcript.suggestion"
        }) || panel.target.is_null()
            || (!codex && !view.session["source"].as_str().is_some_and(super::cc))
        {
            return;
        }
        let valid = visible
            && self
                .live
                .bindings
                .get(&view.id)
                .and_then(|b| controls::target(b).ok())
                .as_ref()
                == Some(&panel.target)
            && self.live.agents.iter().any(|a| {
                a["id"] == view.id
                    && (matches!(a["state"].as_str(), Some("idle" | "done"))
                        || (codex && a["state"] == "running"))
            });
        let change = if valid {
            panel
                .hint
                .poll(launch, &panel.target, Instant::now(), codex)
        } else {
            panel.hint.clear()
        };
        if let Some(hint) = change {
            panel.extra += 1;
            self.events.push(json!({"event":"session.patch","data":{
                "sessionId":view.id, "binding":view.public_binding, "seq":view.seq + panel.extra,
                "ops":[], "suggestion":hint
            }}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn advertised_suggestion_is_polled_only_for_visible_idle_binding() {
        use std::{
            io::{BufRead, BufReader, Write},
            os::unix::net::UnixListener,
        };
        let tmp = tempfile::tempdir().unwrap();
        let socket = UnixListener::bind(tmp.path().join("test.sock")).unwrap();
        let launch = Launch::fixture(tmp.path().join("fixture"));
        let mut c = Catalog::new(Roots::default(), Some(launch));
        let target = json!({"workspace_id":"w","pane_id":"p","terminal_id":"t","session_id":"s"});
        c.live.bindings.insert("s".into(), target.clone());
        c.live.agents.push(json!({"id":"s","state":"idle"}));
        let mut panel = Panel {
            target,
            ..Default::default()
        };
        panel.hint.set_answer(&json!("b".repeat(64)));
        c.view = Some(View {
            id: "s".into(),
            session: json!({"source":"cc101"}),
            binding: "private".into(),
            public_binding: "public".into(),
            seq: 4,
            panel,
        });
        c.poll_suggestion(true);
        assert!(c.view.as_ref().unwrap().panel.hint.pending.is_none());
        c.view.as_mut().unwrap().panel.methods = Methods::parse(&json!({
            "type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,
            "controls_version":1,"methods":["transcript.suggestion"]
        }));
        // Being key is neither necessary nor sufficient. A covered
        // window must not query, even if the terminal is still attached.
        c.page = 1;
        c.refresh_at = Instant::now() + Duration::from_secs(30);
        c.tick(true, false, false);
        assert!(c.view.as_ref().unwrap().panel.hint.pending.is_none());
        c.tick(false, false, true);
        assert!(c.view.as_ref().unwrap().panel.hint.pending.is_some());
        let (mut stream, _) = socket.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let req: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["method"], "transcript.suggestion");
        assert_eq!(req["params"]["answer_anchor"], "b".repeat(64));
        writeln!(
            stream,
            "{}",
            json!({"id":"desktop","result":{"type":"transcript_suggestion",
            "suggestion":{"id":"a".repeat(64),"text":"继续"}}})
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while c.events.is_empty() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
            c.tick(false, false, true);
        }
        let patch = &c.events[0]["data"];
        assert_eq!(patch["seq"], 5);
        assert_eq!(patch["binding"], "public");
        assert_eq!(patch["suggestion"]["text"], "继续");
        c.live.agents[0]["state"] = "running".into();
        c.poll_suggestion(true);
        assert_eq!(c.events[1]["data"]["seq"], 6);
        assert!(c.events[1]["data"]["suggestion"].is_null());
    }

    #[test]
    fn reply_is_filtered_and_late_answers_cannot_revive_a_hint() {
        let id = "a".repeat(64);
        let hint = decode(json!({"type":"transcript_suggestion","suggestion":
            {"id":id,"text":"继续","terminal_id":"hidden"}}))
        .unwrap();
        assert_eq!(hint, json!({"id":id,"text":"继续"}));
        let mut panel = Panel::default();
        let mut begin = json!({"answer_anchor":id});
        panel.filter_reader(&mut begin);
        assert_eq!(begin, json!({}));
        assert_eq!(panel.hint.changed(hint.clone()), Some(hint.clone()));
        assert_eq!(panel.hint.changed(hint.clone()), None);
        let (tx, rx) = mpsc::channel();
        panel.hint.pending = Some(rx);
        let mut user = json!({"answer_anchor":null});
        panel.filter_reader(&mut user);
        assert_eq!(user, json!({"suggestion":null}));
        assert!(tx.send(hint).is_err());
        assert!(panel.hint.answer.is_none());
    }
}
