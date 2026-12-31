//! Resolve user-selected directories again before admission. A project is a
//! workspace, never a path substituted for one by the page.
use super::{projects::invoke, *};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(super) fn missing(path: &Path) -> Option<&'static str> {
    let failure = match fs::canonicalize(path) {
        Ok(actual) if actual != path => return Some("denied"),
        Ok(_) => fs::read_dir(path).err()?,
        Err(e) => e,
    };
    if failure.kind() == std::io::ErrorKind::PermissionDenied {
        return Some("denied");
    }
    if let Ok(rel) = path.strip_prefix("/Volumes") {
        if rel
            .components()
            .next()
            .is_some_and(|volume| !Path::new("/Volumes").join(volume).exists())
        {
            return Some("offline");
        }
    }
    Some("gone")
}
pub(super) fn directory(raw: &str) -> Result<PathBuf, Value> {
    let p = Path::new(raw);
    if !p.is_absolute() || raw.len() > 4096 || raw.contains('\0') {
        return Err(error("denied"));
    }
    let path = p
        .canonicalize()
        .map_err(|_| error(missing(p).unwrap_or("gone")))?;
    if path.to_str().is_none() {
        return Err(error("denied"));
    }
    if let Some(code) = missing(&path) {
        return Err(error(code));
    }
    Ok(path)
}
fn existing<'a>(tree: &'a Value, path: &Path) -> Option<&'a Value> {
    tree["projects"]
        .as_array()?
        .iter()
        .find(|r| r["path"].as_str().is_some_and(|s| Path::new(s) == path))
}
pub(super) fn describe(path: &str, tree: &Value) -> Value {
    let mut item = json!({"path":path,"name":Path::new(path).file_name().and_then(|v|v.to_str()).unwrap_or("/")});
    match directory(path) {
        Err(e) => item["code"] = e["code"].clone(),
        Ok(path) => {
            item["path"] = json!(path);
            item["git"] = path.join(".git").exists().into();
            if let Some(r) = existing(tree, &path) {
                item["projectId"] = r["id"].clone()
            }
        }
    }
    item
}

pub(super) fn destination(p: &Value) -> Result<PathBuf, Value> {
    let name = projects::name(p, "name", 255)?;
    if name.is_empty()
        || matches!(name, "." | ".." | ".git")
        || name.contains('/')
        || name != p["name"]
    {
        return Err(error("name_invalid"));
    }
    let path = directory(string(p, "parent", 4096)?)?.join(name);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_dir() && fs::read_dir(&path).is_ok_and(|mut dir| dir.next().is_none()) => (),
        Ok(_) => return Err(error("target_exists")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => return Err(error("denied")),
    }
    Ok(path)
}
fn create(p: &Value) -> Result<PathBuf, Value> {
    let path = destination(p)?;
    let owned = match fs::create_dir(&path) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && destination(p)? == path => false,
        Err(_) => return Err(error("denied")),
    };
    if p["git"] == true {
        let status = Command::new("/usr/bin/git")
            .current_dir(&path)
            .args(["init", "--template="])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !status.is_ok_and(|s| s.success()) {
            // Never recursively delete: the user may already have added files.
            if owned {
                let _ = fs::remove_dir(&path);
            }
            return Err(error("git_missing"));
        }
    }
    Ok(path)
}

pub(super) fn admit(launch: &Launch, raw: &str, tag: &Value, name: Option<&str>) -> Response {
    let path = directory(raw)?;
    let (tree, prefs) = tree::snapshot(launch)?;
    if let Some(row) = existing(&tree, &path) {
        return Ok(json!({"path":path,"projectId":row["id"],"existed":true}));
    }
    groups::validate(&tree, tag)?;
    let label = name.or_else(|| path.file_name()?.to_str()).unwrap_or("/");
    let created = invoke(
        launch,
        "workspace.create",
        json!({"cwd":path,"focus":false,"label":label}),
        "workspace_created",
    )?;
    let id = string(&created["workspace"], "workspace_id", 256)?;
    let mut result = json!({"path":path,"projectId":id});
    // After a successful create never report a retryable create failure.
    let saved = local::change(launch, |state| {
        state["admitted"][id] = json!({"path":path,"terminal":created["root_pane"]["terminal_id"]});
        if let Some(list) = state["removed"].as_array_mut() {
            list.retain(|r| r["path"] != json!(path));
        }
        Ok(json!({}))
    });
    if let Err(e) = saved {
        result["code"] = e["code"].clone()
    }
    if !tag.is_null() {
        if let Err(e) = groups::save(
            launch,
            &tree,
            &prefs,
            "assign",
            &json!({"projectIds":[id],"tagId":tag}),
        ) {
            result["code"] = e["code"].clone()
        }
    }
    Ok(result)
}
impl Catalog {
    pub(super) fn admission(&mut self, job: &Job) -> Response {
        let p = &job.params;
        if job.method == "folder.home" {
            let home = std::env::var("HOME").map_err(|_| error("denied"))?;
            return Ok(json!({"path":directory(&home)?}));
        }
        let launch = self.launch.as_ref().ok_or_else(|| error("unavailable"))?;
        let tag = &p["tagId"];
        let reply = if job.method == "project.create" {
            groups::validate(&self.tree, tag)?;
            let path = create(p)?;
            let result = admit(
                launch,
                path.to_str().ok_or_else(|| error("denied"))?,
                tag,
                None,
            )?;
            if result["existed"] == true {
                return Err(error("conflict"));
            }
            result
        } else {
            let paths = p["paths"]
                .as_array()
                .filter(|a| a.len() <= 200)
                .ok_or_else(|| error("too_large"))?;
            if job.method == "folder.dropped" {
                let folders = paths
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| Path::new(s).is_dir())
                    .map(|s| describe(s, &self.tree))
                    .collect::<Vec<_>>();
                return Ok(json!({"folders":folders}));
            }
            if job.method == "folder.pick" {
                return Ok(
                    json!({"folders":paths.iter().filter_map(Value::as_str).map(|path|describe(path,&self.tree)).collect::<Vec<_>>()}),
                );
            }
            let items = paths
                .iter()
                .map(|v| {
                    let raw = v.as_str().unwrap_or_default();
                    admit(launch, raw, tag, None)
                        .unwrap_or_else(|e| json!({"path":raw,"code":e["code"]}))
                })
                .collect::<Vec<_>>();
            json!({"items":items})
        };
        self.tree_changed();
        Ok(reply)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_use_exact_paths_and_never_overwrite_links_or_contents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let params = |name: &str| json!({"parent":root,"name":name});
        for name in ["", "..", "a/b", ".", "../bad"] {
            assert!(destination(&params(name)).is_err())
        }
        fs::create_dir(root.join(".git")).unwrap();
        let dir = create(&params("my project")).unwrap();
        assert_eq!(directory(dir.to_str().unwrap()).unwrap(), dir);
        std::os::unix::fs::symlink(&dir, root.join("alias")).unwrap();
        assert!(destination(&params("alias")).is_err());
        let tree = json!({"projects":[{"path":dir,"id":"w"}]});
        assert_eq!(
            describe(root.join("alias").to_str().unwrap(), &tree)["projectId"],
            "w"
        );
        fs::write(dir.join("file"), "do not touch").unwrap();
        assert_eq!(
            create(&params("my project")).unwrap_err()["code"],
            "target_exists"
        );
        fs::rename(&dir, root.join("moved")).unwrap();
        assert_eq!(missing(&dir), Some("gone"));
    }
}
