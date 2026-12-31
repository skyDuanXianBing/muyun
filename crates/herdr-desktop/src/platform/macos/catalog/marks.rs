//! Desktop-owned session metadata. Resolve opaque IDs through the current
//! reader; neither paths nor source IDs are accepted from the page.
use super::*;
fn patch(job: &Job) -> Response {
    let p = &job.params;
    if job.method == "session.rename" {
        let title = projects::name(p, "title", 1024)?;
        if title.chars().count() > 256 {
            return Err(error("name_invalid"));
        }
        return Ok(json!({"title":title}));
    }
    let fields = controls::fields(p, &["pinned", "archived", "unread", "hidden"]);
    if !fields
        .as_object()
        .is_some_and(|v| !v.is_empty() && v.values().all(Value::is_boolean))
    {
        return Err(error("denied"));
    }
    Ok(fields)
}
fn apply(data: &mut Value, id: &str, changes: &Value) {
    if !data.is_object() {
        *data = json!({})
    }
    for (key, v) in changes.as_object().into_iter().flatten() {
        if v == false || v == "" {
            if let Some(flags) = data[id].as_object_mut() {
                flags.remove(key);
            }
        } else {
            data[id][key] = v.clone();
        }
    }
    if data[id].as_object().is_none_or(|v| v.is_empty()) {
        if let Some(attrs) = data.as_object_mut() {
            attrs.remove(id);
        }
    }
}
pub(super) fn filters(p: &Value) -> Response {
    let mut args = json!({});
    if p["archived"] == true {
        args["archived"] = true.into()
    }
    if let Some(filter) = p.get("filter") {
        if !filter.is_object() {
            return Err(error("denied"));
        }
        for key in ["sources", "states"] {
            if let Some(values) = filter.get(key) {
                let values = values
                    .as_array()
                    .filter(|a| {
                        a.len() <= 32 && a.iter().all(|v| v.as_str().is_some_and(|s| s.len() <= 64))
                    })
                    .ok_or_else(|| error("denied"))?;
                args["filter"][key] = json!(values);
            }
        }
    }
    Ok(args)
}
impl Catalog {
    pub(super) fn unhide(&mut self, data: &Value) {
        let (Some(launch), Ok(id)) = (&self.launch, string(data, "id", 256)) else {
            return;
        };
        let result = local::change(launch, |v| {
            apply(&mut v["marks"], id, &json!({"hidden":false}));
            Ok(json!({}))
        });
        if result.is_err() {
            self.refresh_at = Instant::now()
        }
        self.events
            .push(json!({"event":"history.changed","data":{"projectId":data["projectId"]}}));
    }
    pub(super) fn mark(&mut self, job: &Job) -> Response {
        let many = job.method == "session.markMany";
        let patch = patch(job)?;
        let p = &job.params;
        let ids = if many {
            let mut seen = HashSet::new();
            p["sessionIds"]
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= 512)
                .ok_or_else(|| error("denied"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 256 && seen.insert(*s))
                        .ok_or_else(|| error("denied"))
                })
                .collect::<Result<Vec<_>, _>>()?
        } else {
            vec![string(p, "sessionId", 256)?]
        };
        if patch["hidden"] == true {
            self.agents()?;
        }
        let targets = self.call("history.targets", json!({"ids":ids}))?;
        let mut changes = vec![];
        let mut projects = HashSet::new();
        let mut failed = vec![];
        for id in ids {
            let target = targets["items"]
                .as_array()
                .and_then(|a| a.iter().find(|v| v["id"] == id));
            let code = match target {
                Some(t) if t["live"] == true && patch["hidden"] == true => "unsupported",
                Some(t) => {
                    projects.insert(string(t, "projectId", 256)?);
                    changes.push(id);
                    continue;
                }
                None if self.live.agents.iter().any(|a| a["id"] == id) => "unsupported",
                None => "not_found",
            };
            if !many {
                return Err(error(code));
            }
            failed.push(json!({"sessionId":id,"code":code}));
        }
        if !changes.is_empty() {
            let launch = self.launch.as_ref().ok_or_else(|| error("unavailable"))?;
            let attrs = local::change(launch, |v| {
                for id in changes {
                    apply(&mut v["marks"], id, &patch);
                }
                if v["marks"].to_string().len() > 512 * 1024 {
                    return Err(error("too_large"));
                }
                Ok(v["marks"].clone())
            })?;
            self.call("history.attributes", json!({"attributes":attrs}))?;
            let _ = self.agents();
            for pid in projects {
                self.events
                    .push(json!({"event":"history.changed","data":{"projectId":pid}}));
            }
        }
        Ok(match job.method.as_str() {
            "session.rename" => json!({"scope":"local"}),
            "session.markMany" => json!({"failed":failed}),
            _ => json!({}),
        })
    }
}
#[test]
fn flags_merge_independently_and_do_not_take_paths() {
    let mut data = Value::Null;
    apply(&mut data, "a", &json!({"unread":true,"hidden":true}));
    apply(&mut data, "a", &json!({"title":"标题","hidden":false}));
    assert_eq!(data, json!({"a":{"title":"标题","unread":true}}));
    apply(&mut data, "a", &json!({"unread":false,"title":""}));
    assert_eq!(data, json!({}));
    let job = Job {
        id: 1,
        page: 1,
        method: "session.mark".into(),
        params: json!({"path":"/tmp","hidden":"true"}),
    };
    assert!(patch(&job).is_err());
    assert!(filters(&json!({"filter":{"states":false}})).is_err());
}
