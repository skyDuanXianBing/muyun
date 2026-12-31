//! Check all supplied versions before handing *any* literal paths to Git.
//! Do not translate changes of one area into writes to the other side.
use super::*;
use std::{collections::HashSet, ffi::OsStr, os::unix::ffi::OsStrExt};

fn trash(path: &Path) -> Result<(), Value> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let path = path.to_str().ok_or_else(|| error("unsupported"))?;
    objc2::rc::autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), false);
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|_| error("denied"))
    })
}
pub(super) fn restore(
    g: &Git,
    rows: &[&Value],
    mut recycle: impl FnMut(&Path) -> Result<(), Value>,
) -> Response {
    let mut failed = Vec::new();
    let mut tracked = Vec::new();
    let mut untracked = Vec::new();
    for row in rows {
        let path = string(row, "path", 4096)?;
        match row["area"].as_str() {
            Some("unstaged") => tracked.push(path),
            Some("untracked") if row["file"].is_string() => {
                let full = g.root.join(path);
                let (_, m) = regular(&full)?;
                untracked.push((path, full, revision(&m)));
            }
            _ => return Err(error("unsupported")),
        }
    }
    let mut args = vec!["restore", "--worktree", "--"];
    args.extend_from_slice(&tracked);
    if args.iter().map(|s| s.len() + 1).sum::<usize>() > 128 * 1024 {
        return Err(error("too_large"));
    }
    g.check()?;
    if !tracked.is_empty() {
        if let Err(e) = Git::new(g.root, &|| false).read(&args, 65536, &[0]) {
            for path in tracked {
                failed.push(json!({"path":path,"code":e["code"]}))
            }
        }
    }
    for (path, full, rev) in untracked {
        let result = if list::local(g.root, path)
            && regular(&full).is_ok_and(|(_, m)| revision(&m) == rev)
        {
            recycle(&full)
        } else {
            Err(error("changes_stale"))
        };
        if let Err(e) = result {
            failed.push(json!({"path":path,"code":e["code"]}))
        }
    }
    Ok(json!({"failed":failed}))
}
fn unlocked(g: &Git) -> Result<(), Value> {
    let raw = g.read(&["rev-parse", "--git-path", "index.lock"], 4096, &[0])?;
    let path = g
        .root
        .join(OsStr::from_bytes(raw.strip_suffix(b"\n").unwrap_or(&raw)));
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(error("git_locked")),
    }
}
fn validate<'a>(
    g: &Git,
    snapshot: &'a Value,
    method: &str,
    p: &Value,
) -> Result<Vec<&'a Value>, Value> {
    let items = p["items"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 2000)
        .ok_or_else(|| error("denied"))?;
    let mut seen = HashSet::new();
    let mut rows = vec![];
    for item in items {
        let row = list::lookup(snapshot, item)?;
        let path = string(row, "path", 4096)?;
        let area = string(row, "area", 32)?;
        if !matches!(
            (method, area),
            ("changes.stage" | "changes.revert", "unstaged" | "untracked")
                | ("changes.unstage", "staged")
        ) {
            return Err(error("unsupported"));
        }
        if !seen.insert(path) || !list::local(g.root, path) || g.root.join(path).is_dir() {
            return Err(error("denied"));
        }
        if row["status"] == "renamed" && area == "staged" {
            let old = string(row, "from", 4096)?;
            if !list::local(g.root, old) || g.root.join(old).is_dir() {
                return Err(error("denied"));
            }
        }
        rows.push(row)
    }
    Ok(rows)
}
pub(super) fn apply(g: &Git, prefix: &[u8], method: &str, p: &Value) -> Response {
    unlocked(g)?;
    let snapshot = list::read(g, prefix)?;
    let rows = validate(g, &snapshot, method, p)?;
    if method == "changes.revert" {
        return restore(g, &rows, trash);
    }
    let mut args = if method == "changes.stage" {
        vec!["add", "--"]
    } else {
        vec!["reset", "--quiet", "--"]
    };
    for row in &rows {
        args.push(string(row, "path", 4096)?);
        if method == "changes.unstage" && row["status"] == "renamed" {
            args.push(string(row, "from", 4096)?)
        }
    }
    if args.iter().map(|s| s.len() + 1).sum::<usize>() > 128 * 1024 {
        return Err(error("too_large"));
    }
    // A single invocation gives the index one lock and one commit point.
    // No retries: a missing acknowledgement may mean it already completed.
    g.check()?;
    if let Err(e) = Git::new(g.root, &|| false).read(&args, 65536, &[0]) {
        unlocked(g)?;
        return Err(e);
    }
    Ok(json!({}))
}
