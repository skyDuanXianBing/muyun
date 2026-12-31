use super::*;
use std::{
    ffi::CString,
    os::unix::ffi::OsStrExt,
    time::{Duration, Instant},
};

// Do not invoke git, a shell or repository-supplied helpers on untrusted paths.
struct Rule {
    dir: PathBuf,
    pattern: CString,
    folder: bool,
    include: bool,
    relative: bool,
}
fn rules(dir: &Path, stack: &mut Vec<Rule>) {
    for name in [".gitignore", ".ignore"] {
        let Ok((file, _)) = regular(&dir.join(name)) else {
            continue;
        };
        let mut text = String::new();
        if file.take(128 * 1024).read_to_string(&mut text).is_err() {
            continue;
        }
        for s in text
            .lines()
            .map(str::trim_end)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            if stack.len() >= 2048 {
                return;
            }
            let include = s.starts_with('!');
            let s = s.strip_prefix('!').unwrap_or(s);
            let folder = s.ends_with('/');
            let s = s.trim_end_matches('/');
            let relative = s.contains('/');
            let s = s.strip_prefix('/').unwrap_or(s);
            if let Ok(pattern) = CString::new(s) {
                stack.push(Rule {
                    dir: dir.to_owned(),
                    pattern,
                    folder,
                    include,
                    relative,
                })
            }
        }
    }
}
fn ignored(path: &Path, folder: bool, stack: &[Rule]) -> bool {
    let Some(name) = path.file_name() else {
        return true;
    };
    if name == ".git" {
        return true;
    }
    let Ok(name) = CString::new(name.as_bytes()) else {
        return true;
    };
    for r in stack.iter().rev() {
        if r.folder && !folder {
            continue;
        }
        let relative;
        let value = if r.relative {
            let Ok(p) = path.strip_prefix(&r.dir) else {
                continue;
            };
            let Ok(p) = CString::new(p.as_os_str().as_bytes()) else {
                continue;
            };
            relative = p;
            &relative
        } else {
            &name
        };
        // SAFETY: both C strings are alive for the synchronous match.
        if unsafe { libc::fnmatch(r.pattern.as_ptr(), value.as_ptr(), libc::FNM_PATHNAME) } == 0 {
            return !r.include;
        }
    }
    false
}
pub fn list(root: &Path, query: Option<&str>, limit: usize, stale: &dyn Fn() -> bool) -> Response {
    scan(root, query, limit, stale, false)
}
pub fn complete(root: &Path, p: &Value, stale: &dyn Fn() -> bool) -> Response {
    let root = root.canonicalize().map_err(io_error)?;
    let query = p["query"]
        .as_str()
        .filter(|q| q.len() <= 512 && !q.chars().any(char::is_control))
        .ok_or_else(|| error("denied"))?;
    let limit = p["limit"]
        .as_u64()
        .filter(|n| (1..=200).contains(n))
        .ok_or_else(|| error("denied"))?;
    scan(&root, Some(query), limit as usize, stale, true)
}
// Until the provider verifies quoting, offer only a common literal subset.
// In particular, never canonicalize a symlink into an out-of-project mention.
fn literal(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    (relative.len() <= 4096
        && relative
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b)))
    .then(|| relative.to_owned())
}
fn scan(
    root: &Path,
    query: Option<&str>,
    limit: usize,
    stale: &dyn Fn() -> bool,
    completion: bool,
) -> Response {
    let canonical = root.canonicalize().map_err(io_error)?;
    let root = canonical.as_path();
    let query = query.map(str::to_lowercase);
    let mut entries = Vec::new();
    let mut stack = Vec::new();
    let mut dirs = vec![(root.to_owned(), 0, 0)];
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut truncated = false;
    let mut visited = 0;
    'search: while let Some((dir, depth, keep)) = dirs.pop() {
        if stale() {
            return Err(error("unavailable"));
        }
        stack.truncate(keep);
        if query.is_some() {
            rules(&dir, &mut stack)
        }
        let children = match fs::read_dir(&dir) {
            Ok(v) => v,
            Err(e) if depth == 0 => return Err(io_error(e)),
            Err(_) => continue,
        };
        for child in children.flatten() {
            if stale() {
                return Err(error("unavailable"));
            }
            visited += 1;
            if visited > 100_000 || Instant::now() > deadline {
                truncated = true;
                break 'search;
            }
            let path = child.path();
            if let Some(q) = &query {
                let Ok(t) = child.file_type() else { continue };
                if ignored(&path, t.is_dir(), &stack) {
                    continue;
                }
                let relative = if completion {
                    if t.is_symlink() || (!t.is_file() && !t.is_dir()) {
                        continue;
                    }
                    let Some(relative) = literal(root, &path) else {
                        continue;
                    };
                    Some(relative)
                } else {
                    None
                };
                if t.is_dir() && !(completion && q.is_empty()) {
                    if depth < 64 {
                        dirs.push((path.clone(), depth + 1, stack.len()))
                    } else {
                        truncated = true
                    }
                }
                if let Some(relative) = relative {
                    if !relative.to_lowercase().contains(q)
                        || path.canonicalize().ok().as_deref() != Some(path.as_path())
                    {
                        continue;
                    }
                    if entries.len() == limit {
                        truncated = true;
                        break 'search;
                    }
                    entries.push(json!({"path":relative,"name":child.file_name().to_string_lossy(),"kind":if t.is_dir(){"dir"}else{"file"},"insert":format!("@{relative}")}));
                    continue;
                }
                if !child
                    .file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(q)
                {
                    continue;
                }
            }
            let Ok(full) = path.canonicalize() else {
                continue;
            };
            if !full.starts_with(root) {
                continue;
            }
            let Some((mut value, _)) = entry(&full) else {
                continue;
            };
            if entries.len() == limit {
                truncated = true;
                break 'search;
            }
            value["name"] = child.file_name().to_string_lossy().as_ref().into();
            entries.push(value)
        }
    }
    entries.sort_by_cached_key(|e| {
        (
            e["kind"] != "dir",
            e["name"].as_str().unwrap_or("").to_lowercase(),
        )
    });
    if completion {
        Ok(json!({"items":entries,"truncated":truncated}))
    } else {
        Ok(json!({"entries":entries,"truncated":truncated}))
    }
}
