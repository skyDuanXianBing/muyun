//! Normalize v2 submission options without ever forwarding untrusted JSON.
//! A draft receipt is not a WebKit capability: it is usable once, for the
//! originating view and terminal only. The server rechecks the editor revision.
use super::*;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Methods {
    pub enabled: bool,
    names: HashSet<String>,
}
impl Methods {
    pub fn query(launch: &Launch) -> Self {
        Self::parse(
            &delivery::call(launch, "transcript.capabilities", json!({})).unwrap_or_default(),
        )
    }
    pub fn parse(v: &Value) -> Self {
        let enabled = v["type"] == "transcript_capabilities"
            && v["version"] == 1
            && v["submit"] == true
            && v["resume_background"] == true;
        let names = if enabled && v["controls_version"] == 1 {
            v["methods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        } else {
            HashSet::new()
        };
        Self { enabled, names }
    }
    pub fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }
}

#[derive(Default, Clone)]
pub(super) struct Drafts(Arc<Mutex<Slot>>);
#[derive(Default)]
struct Slot {
    serial: u64,
    receipt: Option<(String, Value, String, Instant)>,
}
impl Drafts {
    pub fn reserve(
        &self,
        serial: u64,
        view: &str,
        binding: Option<&Value>,
        clear: bool,
    ) -> Result<Option<String>, Value> {
        let mut slot = self.0.lock().expect("draft");
        let receipt = slot.receipt.take();
        slot.serial = serial;
        if !clear {
            return Ok(None);
        }
        let Some((ticket, target, token, until)) = receipt else {
            return Err(error("needs_confirm"));
        };
        if until <= Instant::now() || ticket != view || Some(&target) != binding {
            return Err(error("needs_confirm"));
        }
        Ok(Some(token))
    }
    pub fn reject(
        &self,
        serial: u64,
        view: &str,
        binding: Option<&Value>,
        mut issue: Value,
    ) -> Value {
        let token = issue.as_object_mut().and_then(|m| m.remove("draft_token"));
        if issue["code"] == "terminal_draft" {
            let mut slot = self.0.lock().expect("draft");
            if let (Some(target), Some(Value::String(token))) = (binding, token) {
                if slot.serial == serial && !token.is_empty() && token.len() <= 4096 {
                    slot.receipt = Some((
                        view.into(),
                        target.clone(),
                        token,
                        Instant::now() + Duration::from_secs(90),
                    ));
                    issue["clearable"] = true.into()
                }
            }
        }
        issue
    }
}

pub(super) struct Intent {
    pub text: String,
    pub files: Vec<Value>,
    pub how: String,
    pub clear: bool,
    pub token: Option<String>,
    command: Option<String>,
}
impl Intent {
    pub fn parse(p: &Value, files: Vec<Value>) -> Result<Self, Value> {
        super::super::files::attachments::verify_batch(&files)?;
        let how = match p.get("delivery") {
            None => "now",
            Some(v) => v
                .as_str()
                .filter(|s| matches!(*s, "now" | "queue" | "steer"))
                .ok_or_else(|| error("denied"))?,
        };
        let clear = match p.get("clearDraft") {
            None => false,
            Some(v) => v.as_bool().ok_or_else(|| error("needs_confirm"))?,
        };
        let command = p
            .get("command")
            .map(|_| string(p, "command", 256).map(str::to_owned))
            .transpose()?;
        let text = p["text"]
            .as_str()
            .filter(|s| s.len() <= 65536)
            .ok_or_else(|| error("denied"))?;
        if (text.trim().is_empty() && files.is_empty())
            || text.chars().any(|c| c.is_control() && c != '\n')
            || text.trim_start().starts_with(['!', '>'])
            || (command.is_some() && (!text.starts_with(['/', '$']) || text.contains('\n')))
            || (command.is_none() && text.trim_start().starts_with('/'))
            || (how == "queue" && !files.is_empty())
            || (clear && (how != "now" || !files.is_empty() || command.is_some()))
            || (command.is_some() && (!files.is_empty() || how == "steer"))
        {
            return Err(error("unsupported"));
        }
        Ok(Self {
            text: text.into(),
            files,
            how: how.into(),
            clear,
            token: None,
            command,
        })
    }
    pub fn method(&self, methods: &Methods) -> Result<&'static str, Value> {
        if !methods.enabled || (self.command.is_some() && !methods.has("transcript.slash")) {
            return Err(error("unsupported"));
        }
        if methods.has("transcript.submit_v2") {
            return Ok("transcript.submit_v2");
        }
        if self.how != "now" || self.clear || self.command.is_some() || !self.files.is_empty() {
            return Err(error("unsupported"));
        }
        Ok("transcript.submit")
    }
    fn verify_capabilities(&self, can: &Value) -> Result<(), Value> {
        if !self.files.is_empty() && can["attach"] != true {
            return Err(error("unsupported_type"));
        }
        if self.how != "now" && can[&self.how] != true {
            return Err(error("unsupported"));
        }
        Ok(())
    }
    pub fn verify(&self, launch: &Launch, methods: &Methods, t: &Value) -> Result<(), Value> {
        if self.how == "now" && self.command.is_none() && self.files.is_empty() {
            return Ok(());
        }
        methods.require("transcript.controls")?;
        let raw = delivery::call(launch, "transcript.controls", t.clone())?;
        if raw["type"] != "transcript_controls" {
            return Err(error("unavailable"));
        }
        let can = &raw["controls"]["can"];
        self.verify_capabilities(can)?;
        if let Some(command) = &self.command {
            if can["slash"] != true {
                return Err(error("unsupported"));
            }
            methods.require("transcript.slash")?;
            let list = delivery::call(launch, "transcript.slash", t.clone())?;
            if list["type"] != "transcript_slash" || !slash::allows(&list, command, &self.text) {
                return Err(error("unsupported"));
            }
        }
        Ok(())
    }
    pub fn apply(&self, params: &mut Value, method: &str) -> Result<(), Value> {
        params["text"] = self.text.as_str().into();
        if method == "transcript.submit_v2" {
            params["delivery"] = self.how.as_str().into();
            if let Some(command) = &self.command {
                params["command"] = command.as_str().into()
            }
            if !self.files.is_empty() {
                params["attachments"] = json!(self.files)
            }
            if self.clear {
                params["clear_draft"] = true.into();
                params["draft_token"] = self
                    .token
                    .as_deref()
                    .ok_or_else(|| error("needs_confirm"))?
                    .into();
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_advertisements_enable_each_method() {
        let mut v = json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"methods":["transcript.controls","transcript.submit_v2"]});
        let old = Methods::parse(&v);
        let queue = Intent::parse(&json!({"text":"a","delivery":"queue"}), vec![]).unwrap();
        assert!(queue.method(&old).is_err());
        for names in [
            json!([]),
            json!(["transcript.controls"]),
            json!(["submit_v2"]),
        ] {
            v["controls_version"] = 1.into();
            v["methods"] = names;
            assert!(queue.method(&Methods::parse(&v)).is_err());
        }
        v["methods"] = json!(["transcript.submit_v2"]);
        assert_eq!(
            queue.method(&Methods::parse(&v)).unwrap(),
            "transcript.submit_v2"
        );
        let basic = Intent::parse(&json!({"text":"a","delivery":"now"}), vec![]).unwrap();
        let mut p = json!({});
        basic.apply(&mut p, basic.method(&old).unwrap()).unwrap();
        assert_eq!(p, json!({"text":"a"}));
        let file = Intent::parse(
            &json!({"text":""}),
            vec![json!({"name":"file","size":16,"mime":"image/png"})],
        )
        .unwrap();
        assert!(file.method(&old).is_err());
        assert!(file.verify_capabilities(&json!({"attach":true})).is_ok());
        for can in [json!({"attach":false}), json!({})] {
            assert_eq!(
                file.verify_capabilities(&can).unwrap_err()["code"],
                "unsupported_type"
            );
            assert_eq!(
                queue.verify_capabilities(&can).unwrap_err()["code"],
                "unsupported"
            );
        }
        assert!(Intent::parse(&json!({"text":"x","clearDraft":"yes"}), vec![]).is_err());
        assert!(Intent::parse(
            &json!({"text":"x","delivery":"queue","clearDraft":true}),
            vec![]
        )
        .is_err());
    }
    #[test]
    fn clear_is_single_use_view_and_terminal_scoped_and_late_rejections_cannot_rearm_it() {
        let d = Drafts::default();
        let a = json!({"terminal_id":"a"});
        let b = json!({"terminal_id":"b"});
        let issue = || json!({"code":"terminal_draft","draft_token":"secret"});
        for (view, t, valid) in [("other", &a, false), ("v", &b, false), ("v", &a, true)] {
            d.reserve(1, "v", Some(&a), false).unwrap();
            let e = d.reject(1, "v", Some(&a), issue());
            assert_eq!(e, json!({"code":"terminal_draft","clearable":true}));
            assert_eq!(d.reserve(2, view, Some(t), true).is_ok(), valid);
            assert_eq!(
                d.reject(1, "v", Some(&a), issue()),
                json!({"code":"terminal_draft"})
            );
            assert!(d.reserve(3, "v", Some(&a), true).is_err());
        }
    }
}
