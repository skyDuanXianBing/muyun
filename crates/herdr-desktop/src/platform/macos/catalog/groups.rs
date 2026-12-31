//! Group names and memberships belong to the client shell. Send only a
//! conditional edit to the bundled helper, not a replacement preference file.
use super::{
    projects::{block, invoke, project},
    *,
};

pub(super) fn save(
    launch: &Launch,
    tree: &Value,
    expected: &Value,
    method: &str,
    params: &Value,
) -> Response {
    let visible = tree["tags"]
        .as_array()
        .ok_or_else(|| error("unavailable"))?
        .iter()
        .filter_map(|t| t["id"].as_str())
        .filter(|id| *id != "untagged")
        .collect::<Vec<_>>();
    let result = pipe::inspect_input(
        launch,
        &["desktop-tags", "edit"],
        Some(json!({"expected":expected,"visible":visible,"method":method,"params":params})),
    )?;
    if let Some(code) = result["code"].as_str() {
        return Err(error(code));
    }
    if !result["groups"].is_array() {
        return Err(error("unavailable"));
    }
    Ok(result)
}

pub(super) fn ids(p: &Value) -> Result<Vec<&str>, Value> {
    let ids = p["projectIds"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 512)
        .ok_or_else(|| error("denied"))?;
    let mut seen = HashSet::new();
    ids.iter()
        .map(|v| {
            v.as_str()
                .filter(|id| !id.is_empty() && id.len() <= 256 && seen.insert(*id))
                .ok_or_else(|| error("conflict"))
        })
        .collect()
}

fn ordered(tree: &Value, selected: &[&str]) -> Result<Vec<String>, Value> {
    let mut all = HashSet::new();
    for id in selected {
        let row = project(tree, id)?;
        if row["worktreeOf"]
            .as_str()
            .is_some_and(|root| !selected.contains(&root))
        {
            return Err(error("conflict"));
        }
        all.extend(block(tree, id));
    }
    Ok(tree["projects"]
        .as_array()
        .ok_or_else(|| error("conflict"))?
        .iter()
        .filter_map(|r| r["id"].as_str())
        .filter(|id| all.contains(*id))
        .map(str::to_owned)
        .collect())
}

impl Catalog {
    pub(super) fn manage_groups(&mut self, job: &Job) -> Response {
        let launch = self.launch.as_ref().ok_or_else(|| error("unavailable"))?;
        let (tree, prefs) = tree::snapshot(launch)?;
        if self.tree != tree {
            self.load_tree();
            return Err(error("conflict"));
        }
        let p = &job.params;
        let method = job.method.as_str();
        if method.starts_with("tag.") {
            save(launch, &tree, &prefs, method, p)?;
        } else {
            let many = method == "project.moveMany";
            let selected = if many {
                ids(p)?
            } else {
                vec![string(p, "projectId", 256)?]
            };
            let members = ordered(&tree, &selected)?;
            let tag = p.get("tagId");
            if let Some(before) = p.get("before") {
                if many && tag.is_some() {
                    return Err(error("unsupported"));
                }
                let mut args = json!({"workspace_ids":members});
                if !before.is_null() {
                    let id = string(p, "before", 256)?;
                    let target = project(&tree, id)?;
                    if members.iter().any(|x| x == id) || target["worktreeOf"].is_string() {
                        return Err(error("conflict"));
                    }
                    args["before_workspace_id"] = before.clone();
                }
                if let Some(t) = tag {
                    validate(&tree, t)?;
                }
                invoke(launch, "workspace.move_block", args, "workspace_list")?;
            } else if tag.is_none() {
                return Err(error("denied"));
            }
            if let Some(t) = tag {
                validate(&tree, t)?;
                save(
                    launch,
                    &tree,
                    &prefs,
                    "assign",
                    &json!({"projectIds":members,"tagId":t}),
                )?;
            }
        }
        self.tree_changed();
        Ok(json!({}))
    }
}
pub(super) fn validate(tree: &Value, tag: &Value) -> Result<(), Value> {
    if tag.is_null()
        || tree["palette"]
            .as_array()
            .is_some_and(|a| a.iter().any(|t| t["id"] == *tag))
    {
        Ok(())
    } else {
        Err(error("conflict"))
    }
}

#[test]
fn batch_keeps_snapshot_order_and_whole_worktrees() {
    let tree = json!({"projects":[{"id":"b"},{"id":"c","worktreeOf":"a"},{"id":"d"},{"id":"a"}]});
    assert_eq!(ordered(&tree, &["a", "b"]).unwrap(), ["b", "c", "a"]);
    assert!(ordered(&tree, &["c"]).is_err());
    assert!(ids(&json!({"projectIds":["a","a"]})).is_err());
}
