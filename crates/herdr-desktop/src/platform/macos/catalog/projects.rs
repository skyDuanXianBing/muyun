//! Desktop sidebar actions. Resolve every target from the current server
//! snapshot; WebContent cannot provide a cwd, launch command, or force token.
use super::*;
use std::{
    path::Path,
    process::{Command, Stdio},
};

pub(super) fn confirm(p: &Value) -> Result<(), Value> {
    if p["confirm"] == true {
        Ok(())
    } else {
        Err(error("needs_confirm"))
    }
}
pub(super) fn name<'a>(p: &'a Value, key: &str, max: usize) -> Result<&'a str, Value> {
    p[key]
        .as_str()
        .filter(|s| s.len() <= max && !s.chars().any(char::is_control))
        .map(str::trim)
        .ok_or_else(|| error("name_invalid"))
}
pub(super) fn project<'a>(tree: &'a Value, id: &str) -> Result<&'a Value, Value> {
    tree["projects"]
        .as_array()
        .and_then(|a| a.iter().find(|r| r["id"] == id))
        .ok_or_else(|| error("workspace_not_found"))
}
pub(super) fn block(tree: &Value, id: &str) -> Vec<String> {
    tree["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["id"] == id || row["worktreeOf"] == id)
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}
pub(super) fn invoke(launch: &Launch, method: &str, params: Value, kind: &str) -> Response {
    let result = delivery::call(launch, method, params)?;
    if result["type"] == kind {
        Ok(result)
    } else {
        Err(error("unavailable"))
    }
}
fn open(project: &Value, p: &Value) -> Response {
    let app = match p["app"].as_str() {
        Some("vscode") => "Visual Studio Code",
        Some("finder") => "Finder",
        _ => return Err(error("unsupported")),
    };
    let path = Path::new(string(project, "path", 4096)?);
    if !path.is_absolute() || !path.is_dir() || path.canonicalize().ok().as_deref() != Some(path) {
        return Err(error("not_found"));
    }
    let result = Command::new("/usr/bin/open")
        .args(["-a", app])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if result.is_ok_and(|s| s.success()) {
        Ok(json!({}))
    } else {
        Err(error("unavailable"))
    }
}
fn list(launch: &Launch, id: &str) -> Response {
    let result = invoke(
        launch,
        "worktree.list",
        json!({"workspace_id":id}),
        "worktree_list",
    )?;
    let items = result["worktrees"]
        .as_array()
        .ok_or_else(|| error("unavailable"))?
        .iter()
        .filter(|v| {
            v["is_bare"] != true
                && v["is_prunable"] != true
                && v["path"]
                    .as_str()
                    .is_some_and(|s| Path::new(s).is_absolute())
        })
        .map(|v| {
            let mut item = controls::fields(v, &["path", "branch"]);
            if let Some(project) = v["open_workspace_id"].as_str() {
                item["projectId"] = project.into()
            }
            item
        })
        .collect::<Vec<_>>();
    Ok(json!({"items":items}))
}
fn reorder(tree: &Value, id: &str, p: &Value) -> Response {
    let ids = block(tree, id);
    if ids.is_empty() {
        return Err(error("workspace_not_found"));
    }
    let mut params = json!({"workspace_ids":ids});
    if !p["before"].is_null() {
        let before = string(p, "before", 256)?;
        project(tree, before)?;
        if ids.iter().any(|v| v == before) {
            return Err(error("conflict"));
        }
        params["before_workspace_id"] = before.into();
    }
    Ok(params)
}
#[derive(Default)]
pub(super) struct Removal(Option<(Value, Instant)>);
impl Removal {
    fn check(&mut self, row: &Value, p: &Value) -> Result<bool, Value> {
        confirm(p)?;
        let ticket = self.0.take();
        if !row["worktreeOf"].is_string() {
            return Err(error("denied"));
        }
        match p.get("force") {
            None | Some(Value::Bool(false)) => Ok(false),
            Some(Value::Bool(true))
                if ticket.is_some_and(|(seen, until)| seen == *row && until > Instant::now()) =>
            {
                Ok(true)
            }
            _ => Err(error("needs_confirm")),
        }
    }
    fn remove(&mut self, launch: &Launch, row: &Value, p: &Value) -> Response {
        let force = self.check(row, p)?;
        let result = invoke(
            launch,
            "worktree.remove",
            json!({"workspace_id":row["id"],"force":force}),
            "worktree_removed",
        );
        if !force
            && result
                .as_ref()
                .is_err_and(|e| e["code"] == "worktree_dirty")
        {
            self.0 = Some((row.clone(), Instant::now() + Duration::from_secs(90)))
        }
        result.map(|_| json!({}))
    }
}
impl Catalog {
    pub(super) fn project_action(&mut self, job: &Job) -> Response {
        let p = &job.params;
        let method = job.method.as_str();
        if matches!(method, "project.close" | "worktree.remove") {
            confirm(p)?
        }
        let id = string(p, "projectId", 256)?;
        let row = project(&self.tree, id)?;
        if method == "project.openIn" {
            return open(row, p);
        }
        let launch = self.launch.as_ref().ok_or_else(|| error("unavailable"))?;
        if matches!(method, "project.close" | "worktree.remove" | "project.move") {
            let latest = tree::load(launch)?;
            if project(&latest, id)? != row || block(&latest, id) != block(&self.tree, id) {
                return Err(error("conflict"));
            }
        }
        let mut reply = json!({});
        match method {
            "project.rename" => {
                let label = name(p, "name", 256)?;
                let label = if label.is_empty() {
                    Path::new(string(row, "path", 4096)?)
                        .file_name()
                        .and_then(|v| v.to_str())
                        .unwrap_or("/")
                } else {
                    label
                };
                invoke(
                    launch,
                    "workspace.rename",
                    json!({"workspace_id":id,"label":label}),
                    "workspace_info",
                )?;
            }
            "project.newTab" => {
                invoke(
                    launch,
                    "tab.create",
                    json!({"workspace_id":id,"cwd":row["path"],"focus":false}),
                    "tab_created",
                )?;
            }
            "project.close" => {
                let group = p["group"] == true;
                if group && (row["worktreeOf"].is_string() || block(&self.tree, id).len() < 2) {
                    return Err(error("conflict"));
                }
                invoke(
                    launch,
                    "workspace.close",
                    json!({"workspace_id":id,"close_group":group}),
                    "ok",
                )?;
            }
            "project.move" => {
                if p.get("tagId").is_some() || p.get("before").is_none() {
                    return Err(error("unsupported"));
                }
                let params = reorder(&self.tree, id, p)?;
                invoke(launch, "workspace.move_block", params, "workspace_list")?;
            }
            "worktree.remove" => {
                self.removal.remove(launch, row, p)?;
            }
            "worktree.list" | "worktree.create" | "worktree.open"
                if row["git"] == true && row["worktreeOf"].is_null() =>
            {
                let mut args = json!({"workspace_id":id,"focus":false});
                let (api, kind) = match method {
                    "worktree.list" => return list(launch, id),
                    "worktree.create" => {
                        let branch = name(p, "branch", 255)?;
                        if branch.is_empty()
                            || branch.starts_with('-')
                            || branch.contains("..")
                            || branch.chars().any(char::is_whitespace)
                        {
                            return Err(error("name_invalid"));
                        }
                        args["branch"] = branch.into();
                        ("worktree.create", "worktree_created")
                    }
                    _ => {
                        let path = string(p, "path", 4096)?;
                        if !list(launch, id)?["items"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|v| v["path"] == path))
                        {
                            return Err(error("not_found"));
                        }
                        args["path"] = path.into();
                        ("worktree.open", "worktree_opened")
                    }
                };
                let item = invoke(launch, api, args, kind)?;
                reply["projectId"] = string(&item["workspace"], "workspace_id", 256)?.into();
            }
            _ => return Err(error("unsupported")),
        }
        self.tree_changed();
        Ok(reply)
    }
    pub(super) fn tree_changed(&mut self) {
        let cursor = self.events.len();
        self.load_tree();
        if !self.events[cursor..]
            .iter()
            .any(|e| e["event"] == "tree.changed")
        {
            self.events
                .push(json!({"event":"tree.changed","data":self.tree}));
        }
        self.refresh_at = Instant::now();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn force_requires_a_prior_dirty_result_for_this_checkout_and_a_second_confirmation() {
        let row = json!({"id":"b","worktreeOf":"a","path":"/b"});
        let mut guard = Removal::default();
        let force = json!({"force":true,"confirm":true});
        assert!(guard.check(&row, &force).is_err());
        assert!(guard.check(&row, &json!({"confirm":"true"})).is_err());
        assert!(guard
            .check(&json!({"id":"a"}), &json!({"confirm":true}))
            .is_err());
        guard.0 = Some((row.clone(), Instant::now() + Duration::from_secs(10)));
        assert!(guard
            .check(&json!({"id":"c","worktreeOf":"a"}), &force)
            .is_err());
        guard.0 = Some((row.clone(), Instant::now() + Duration::from_secs(10)));
        assert_eq!(guard.check(&row, &force), Ok(true));
        assert!(guard.check(&row, &force).is_err());
    }
    #[test]
    fn reorder_preserves_noncontiguous_checkout_groups_and_rejects_unknown_targets() {
        let tree = json!({"projects":[{"id":"a"},{"id":"b"},{"id":"c","worktreeOf":"a"}]});
        assert_eq!(
            reorder(&tree, "a", &json!({"before":"b"})).unwrap(),
            json!({"workspace_ids":["a","c"],"before_workspace_id":"b"})
        );
        for id in ["a", "c", "missing"] {
            assert!(reorder(&tree, "a", &json!({"before":id})).is_err())
        }
        assert_eq!(
            reorder(&tree, "b", &json!({"before":null})).unwrap(),
            json!({"workspace_ids":["b"]})
        );
    }
}
