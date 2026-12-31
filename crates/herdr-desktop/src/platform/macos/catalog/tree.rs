use super::*;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
pub fn load(launch: &Launch) -> Response {
    snapshot(launch).map(|(tree, _)| tree)
}
pub(super) fn snapshot(launch: &Launch) -> Result<(Value, Value), Value> {
    use super::super::metrics::mark;
    std::thread::scope(|scope| {
        let tags = scope.spawn(|| {
            mark("tags_start");
            let result = pipe::inspect(launch, &["desktop-tags"]);
            mark("tags_ready");
            result
        });
        mark("snapshot_start");
        let snapshot = pipe::inspect(launch, &["api", "snapshot"]);
        mark("snapshot_ready");
        let tags = tags.join().map_err(|_| error("unavailable"))??;
        let mut snapshot = snapshot?["result"]["snapshot"].take();
        if !snapshot.is_object() {
            return Err(error("unavailable"));
        }
        snapshot["admitted"] = local::get(launch)?["admitted"].clone();
        Ok((project(&snapshot, &tags)?, tags))
    })
}
fn root(s: &Value, w: &Value) -> Option<PathBuf> {
    let local = |p: &str| {
        Path::new(p)
            .is_absolute()
            .then(|| Path::new(p).canonicalize().ok())
            .flatten()
            .filter(|p| p.is_dir())
    };
    // Keep launch cwd distinct from browsing and history ownership. Focus,
    // active tabs and foreground processes are not workspace identities.
    let pane = s["panes"]
        .as_array()?
        .iter()
        .find(|p| p["workspace_id"] == w["workspace_id"]);
    let selected = pane.and_then(|p| p["cwd"].as_str()).and_then(local);
    if let Some(tree) = w.get("worktree").filter(|v| !v.is_null()) {
        let checkout = local(tree["checkout_path"].as_str()?)?;
        return match pane {
            None => Some(checkout),
            Some(_) => selected.map(|p| {
                if p.starts_with(&checkout) {
                    p
                } else {
                    checkout
                }
            }),
        };
    }
    selected
}
pub(super) fn same_catalog(a: &Value, b: &Value) -> bool {
    let (Some(left), Some(right)) = (a["projects"].as_array(), b["projects"].as_array()) else {
        return false;
    };
    if left.len() != right.len() {
        return false;
    }
    let rows: HashMap<_, _> = left
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, (&p["name"], &p["path"], &p["missing"]))))
        .collect();
    rows.len() == left.len()
        && right.iter().all(|p| {
            p["id"].as_str().and_then(|id| rows.get(id))
                == Some(&(&p["name"], &p["path"], &p["missing"]))
        })
}
fn project(s: &Value, prefs: &Value) -> Response {
    let workspaces = s["workspaces"]
        .as_array()
        .ok_or_else(|| error("unavailable"))?;
    let tags = prefs["tags"]
        .as_array()
        .ok_or_else(|| error("unavailable"))?;
    let mut parents = HashMap::new();
    let mut linked = HashSet::new();
    for w in workspaces {
        let tree = &w["worktree"];
        if let Some(key) = tree["repo_key"].as_str() {
            if tree["is_linked_worktree"] == true {
                linked.insert(key);
            } else if let Some(id) = w["workspace_id"].as_str() {
                parents.entry(key).or_insert(id);
            }
        }
    }
    let mut projects = vec![];
    let mut used = HashSet::new();
    for w in workspaces {
        let Some(id) = w["workspace_id"].as_str() else {
            continue;
        };
        let pane = s["panes"]
            .as_array()
            .and_then(|a| a.iter().find(|p| p["workspace_id"] == id));
        let saved = &s["admitted"][id];
        let known = saved["path"].as_str().filter(|path| {
            Path::new(path).is_absolute()
                && pane.is_some_and(|p| {
                    p["cwd"] == *path
                        || (saved["terminal"].is_string() && saved["terminal"] == p["terminal_id"])
                })
        });
        let fallback = w["worktree"]["checkout_path"]
            .as_str()
            .or_else(|| pane?["cwd"].as_str())
            .filter(|path| Path::new(path).is_absolute());
        let Some(path) = known
            .map(PathBuf::from)
            .or_else(|| root(s, w))
            .or_else(|| fallback.map(PathBuf::from))
        else {
            continue;
        };
        let group = w["worktree"]["repo_key"]
            .as_str()
            .filter(|key| linked.contains(key))
            .and_then(|key| parents.get(key))
            .copied()
            .unwrap_or(id);
        let tag = prefs["colors"][group]
            .as_str()
            .filter(|key| tags.iter().any(|t| t["id"] == *key))
            .unwrap_or("untagged");
        used.insert(tag);
        let name = w["label"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| path.file_name()?.to_str())
            .unwrap_or("/");
        let browse = super::super::files::browse_root(&path);
        let browse = (browse != path || path.join(".git").exists()).then_some(browse);
        let mut item = json!({"id":id,"tagId":tag,"name":name,"path":path,"git":browse.is_some()});
        if let Some(root) = browse {
            item["browseRoot"] = json!(root)
        }
        if let Some(code) = admission::missing(&path) {
            if let Some(m) = item.as_object_mut() {
                m.remove("browseRoot");
            }
            item["missing"] = code.into();
            item["git"] = false.into();
        }
        if group != id && w["worktree"]["is_linked_worktree"] == true {
            item["worktreeOf"] = group.into()
        }
        projects.push(item);
    }
    let order = prefs["groups"].as_array().map_or(&[][..], Vec::as_slice);
    let mut visible: Vec<_> = tags
        .iter()
        .filter(|t| {
            order.contains(&t["id"]) || t["id"].as_str().is_some_and(|id| used.contains(id))
        })
        .cloned()
        .collect();
    visible.sort_by_key(|t| {
        order
            .iter()
            .position(|id| *id == t["id"])
            .unwrap_or(usize::MAX)
    });
    if used.contains("untagged") {
        visible.push(json!({"id":"untagged","name":"未分组","color":"#8e8e93"}))
    }
    Ok(json!({"tags":visible,"projects":projects,"palette":tags}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_and_color_do_not_change_catalog_identity() {
        let a = json!({"projects":[{"id":"p","path":"/p","name":"P"},{"id":"q"}]});
        let mut b =
            json!({"projects":[{"id":"q"},{"id":"p","path":"/p","name":"P","tagId":"red"}]});
        assert!(same_catalog(&a, &b));
        b["projects"][1]["path"] = "/other".into();
        assert!(!same_catalog(&a, &b));
    }
    #[test]
    fn selection_is_the_launch_path_not_the_checkout_boundary() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let repo = base.join("repo");
        let sub = repo.join("folder");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::os::unix::fs::symlink(&sub, base.join("alias")).unwrap();
        for cwd in [sub.clone(), base.join("alias")] {
            for wt in [
                Value::Null,
                json!({"checkout_path":repo,"is_linked_worktree":true}),
            ] {
                let snapshot = json!({"workspaces":[{"workspace_id":"p","worktree":wt}],"panes":[{"workspace_id":"p","cwd":cwd},{"workspace_id":"p","cwd":repo,"focused":true}]});
                let v = project(&snapshot, &json!({"tags":[]})).unwrap();
                assert_eq!(v["projects"][0]["path"], json!(sub));
                assert_eq!(v["projects"][0]["browseRoot"], json!(repo));
            }
        }
    }
    #[test]
    fn linked_checkout_uses_first_parent_tag_even_if_parent_is_later() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().canonicalize().unwrap();
        let b = a.join("b");
        std::fs::create_dir(&b).unwrap();
        let s = json!({"workspaces":[{"workspace_id":"b","label":"B","worktree":{"repo_key":"r","checkout_path":b,"is_linked_worktree":true}},{"workspace_id":"a","label":"A","worktree":{"repo_key":"r","checkout_path":a}},{"workspace_id":"u","label":"U"}],"panes":[{"workspace_id":"u","cwd":a}]});
        let tree=project(&s,&json!({"tags":[{"id":"red","name":"紧急"},{"id":"other"}],"colors":{"a":"red","b":"other"}})).unwrap();
        assert_eq!(tree["projects"][0]["tagId"], "red");
        assert_eq!(tree["projects"][0]["worktreeOf"], "a");
        assert_eq!(tree["palette"].as_array().unwrap().len(), 2);
        assert_eq!(tree["projects"][0]["path"], json!(b));
        assert_eq!(tree["tags"][1]["name"], "未分组");
        assert_eq!(tree["projects"][2]["tagId"], "untagged")
    }
}
