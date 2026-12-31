//! A removal closes exactly the selected workspaces. Undo re-admits their
//! directories, not their processes, tabs or command lines.
use super::{
    projects::{invoke, project},
    *,
};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

fn records(tree: &Value, ids: &[&str], undo: &str, now: u64) -> Result<Vec<Value>, Value> {
    for id in ids {
        project(tree, id)?;
    }
    let rows = tree["projects"]
        .as_array()
        .ok_or_else(|| error("conflict"))?;
    Ok(rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r["id"].as_str().is_some_and(|id| ids.contains(&id)))
        .map(|(i, row)| {
            let mut record = controls::fields(row, &["id", "name", "path", "tagId", "worktreeOf"]);
            record["removedAt"] = now.into();
            record["undo"] = undo.into();
            record["index"] = i.into();
            if let Some(next) = rows.get(i + 1) {
                record["before"] = next["id"].clone();
                record["nextPath"] = next["path"].clone();
            }
            record
        })
        .collect())
}
fn remove(launch: &Launch, displayed: &Value, p: &Value) -> Response {
    projects::confirm(p)?;
    let ids = groups::ids(p)?;
    let (tree, prefs) = tree::snapshot(launch)?;
    if displayed != &tree {
        return Err(error("conflict"));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| error("internal"))?;
    let undo = format!("{}-{}", std::process::id(), stamp.as_nanos());
    let mut rows = records(&tree, &ids, &undo, stamp.as_millis() as u64)?;
    // Capture the restore points before closing anything. Open paths are
    // filtered out of recent/undo until closure is independently visible.
    local::change(launch, |v| {
        let mut items = v["removed"].as_array().cloned().unwrap_or_default();
        items.retain(|old| !rows.iter().any(|r| r["path"] == old["path"]));
        items.splice(0..0, rows.clone());
        v["removed"] = items.into();
        Ok(json!({}))
    })?;
    // Promote implicit groups before removing the last member. Never remove
    // the actual mappings before a workspace close is acknowledged.
    if rows.iter().any(|r| r["tagId"] != "untagged") {
        groups::save(launch, &tree, &prefs, "retain", &json!({}))?;
    }
    rows.sort_by_key(|r| !r["worktreeOf"].is_string());
    let mut failed = vec![];
    for r in rows {
        let id = &r["id"];
        if let Err(e) = invoke(
            launch,
            "workspace.close",
            json!({"workspace_id":id,"close_group":false}),
            "ok",
        ) {
            failed.push(json!({"projectId":id,"code":e["code"]}));
        }
    }
    Ok(json!({"undoId":undo,"failed":failed}))
}
fn restore_one(launch: &Launch, row: &Value) -> Response {
    let tree = tree::load(launch)?;
    let tag = tree["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| t["id"] == row["tagId"] && t["id"] != "untagged")
        .map_or(&Value::Null, |t| &t["id"]);
    let mut result = admission::admit(
        launch,
        string(row, "path", 4096)?,
        tag,
        row["name"].as_str(),
    )?;
    if result["existed"] != true {
        let rows = tree["projects"]
            .as_array()
            .ok_or_else(|| error("unavailable"))?;
        let before = rows
            .iter()
            .find(|p| p["id"] == row["before"])
            .or_else(|| rows.iter().find(|p| p["path"] == row["nextPath"]))
            .or_else(|| rows.get(row["index"].as_u64()? as usize));
        if let Some(target) = before {
            if let Err(e) = invoke(
                launch,
                "workspace.move_block",
                json!({"workspace_ids":[result["projectId"]],"before_workspace_id":target["id"]}),
                "workspace_list",
            ) {
                result["code"] = e["code"].clone()
            }
        }
    }
    Ok(result)
}
impl Catalog {
    pub(super) fn recent(&mut self, job: &Job) -> Response {
        let launch = self.launch.as_ref().ok_or_else(|| error("unavailable"))?;
        let p = &job.params;
        if job.method == "project.remove" {
            let result = remove(launch, &self.tree, p);
            self.tree_changed();
            return result;
        }
        if job.method == "project.forget" {
            let path = string(p, "path", 4096)?;
            return local::change(launch, |v| {
                if let Some(items) = v["removed"].as_array_mut() {
                    items.retain(|r| r["path"] != path);
                }
                Ok(json!({}))
            });
        }
        let state = local::get(launch)?;
        let tree = tree::load(launch)?;
        let mut rows = state["removed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                !tree["projects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|project| project["path"] == r["path"])
            });
        if job.method == "project.removed" {
            let items = rows
                .take(limit(p, 512)? as usize)
                .map(|r| {
                    let mut item = controls::fields(r, &["path", "name", "removedAt"]);
                    if let Some(code) = r["path"]
                        .as_str()
                        .and_then(|s| admission::missing(Path::new(s)))
                    {
                        item["missing"] = code.into();
                    }
                    item
                })
                .collect::<Vec<_>>();
            return Ok(json!({"items":items}));
        }
        let selected = if let Some(id) = p["undoId"].as_str() {
            rows.filter(|r| r["undo"] == id).collect::<Vec<_>>()
        } else {
            let path = string(p, "path", 4096)?;
            rows.find(|r| r["path"] == path).into_iter().collect()
        };
        if selected.is_empty() {
            return Err(error("undo_gone"));
        }
        let mut items = selected
            .into_iter()
            .rev()
            .map(|row| {
                restore_one(launch, row)
                    .unwrap_or_else(|e| json!({"path":row["path"],"code":e["code"]}))
            })
            .collect::<Vec<_>>();
        items.reverse();
        self.tree_changed();
        Ok(json!({"items":items}))
    }
}
#[test]
fn capture_in_original_order_even_for_disjoint_selection() {
    let tree = json!({"projects":[{"id":"a","path":"/a","name":"A","tagId":"blue"},{"id":"b","path":"/b"},{"id":"c","path":"/c"}]});
    let rows = records(&tree, &["c", "a"], "undo", 123).unwrap();
    assert_eq!(rows[0]["name"], "A");
    assert_eq!(rows[0]["tagId"], "blue");
    assert_eq!(rows[0]["before"], "b");
    assert_eq!(rows[1]["index"], 2);
    assert!(records(&tree, &["a", "missing"], "undo", 123).is_err());
}
