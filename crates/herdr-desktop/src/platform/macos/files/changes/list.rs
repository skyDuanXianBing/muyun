use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Component;

fn version(v: impl Hash) -> String {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    format!("{:016x}", h.finish())
}
// Reject traversal including intermediate symlinks. A missing component is
// valid for a tracked deletion, never an excuse to canonicalize outside root.
pub(super) fn local(root: &Path, path: &str) -> bool {
    if path.is_empty() || path.len() > 4096 || path.contains('\0') {
        return false;
    }
    let mut dir = root.to_owned();
    for c in Path::new(path).components() {
        let Component::Normal(part) = c else {
            return false;
        };
        if part.eq_ignore_ascii_case(".git") {
            return false;
        }
        dir.push(part);
        match dir.symlink_metadata() {
            Ok(m) if m.is_symlink() => return false,
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return false,
        }
    }
    true
}
fn rel<'a>(raw: &'a [u8], prefix: &[u8]) -> Option<&'a str> {
    std::str::from_utf8(raw.strip_prefix(prefix)?)
        .ok()
        .filter(|s| !s.is_empty())
}
fn status(code: u8) -> &'static str {
    match code {
        b'A' | b'?' => "added",
        b'D' => "deleted",
        b'R' | b'C' => "renamed",
        b'T' => "type",
        _ => "modified",
    }
}

pub(super) fn read(g: &Git, prefix: &[u8]) -> Response {
    let records = g.read(
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ],
        64 * 1024 * 1024,
        &[0],
    )?;
    parse(g, prefix, &records)
}
#[cfg(test)]
#[test]
fn unsupported_filename_is_counted_without_moving_the_next_row() {
    // APFS refuses to create such names. Feed the actual -z boundary instead.
    let tmp = tempfile::tempdir().unwrap();
    let result = parse(
        &Git::new(tmp.path(), &|| false),
        b"",
        b"? bad\xff\0? next\nfile\0",
    )
    .unwrap();
    assert_eq!(result["total"], 2);
    assert_eq!(result["files"][0]["path"], "next\nfile");
    assert_eq!(result["truncated"], true);
}
#[cfg(test)]
#[test]
fn summary_counts_beyond_the_display_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let records = (0..2099)
        .map(|i| format!("? item-{i}\0"))
        .collect::<String>();
    let result = parse(&Git::new(tmp.path(), &|| false), b"", records.as_bytes()).unwrap();
    assert_eq!(result["total"], 2099);
    assert_eq!(result["files"].as_array().unwrap().len(), 2000);
    assert_eq!(result["truncated"], true);
}
fn parse(g: &Git, prefix: &[u8], records: &[u8]) -> Response {
    let mut rows = records.split(|b| *b == 0);
    let mut files = vec![];
    let mut total = 0;
    let mut outside = 0;
    let mut head = &[][..];
    let mut branch = None;
    while let Some(line) = rows.next() {
        g.check()?;
        if let Some(v) = line.strip_prefix(b"# branch.head ") {
            branch = std::str::from_utf8(v).ok().filter(|s| *s != "(detached)");
            continue;
        }
        if let Some(v) = line.strip_prefix(b"# branch.oid ") {
            head = v;
            continue;
        }
        let fields = match line.first() {
            Some(b'1') => 9,
            Some(b'2') => 10,
            Some(b'u') => 11,
            Some(b'?') => 2,
            _ => continue,
        };
        let mut cols = line.splitn(fields, |b| *b == b' ');
        let kind = cols.next().unwrap_or_default();
        let xy = cols.next().unwrap_or_default();
        let path = if fields == 2 {
            xy
        } else {
            cols.last().unwrap_or_default()
        };
        let from = if kind == b"2" {
            Some(rows.next().ok_or_else(|| error("unavailable"))?)
        } else {
            None
        };
        let mut add = |area: &str, code: u8| {
            if !path.starts_with(prefix) {
                outside += 1;
                return;
            }
            total += 1;
            if files.len() >= 2000 {
                return;
            }
            let Some(relative) = rel(path, prefix) else {
                return;
            };
            let absolute = g.root.join(relative);
            let safe = local(g.root, relative);
            let metadata = safe.then(|| absolute.symlink_metadata().ok()).flatten();
            let stamp = metadata.as_ref().map(revision);
            let rev = version((area, head, line, from, stamp));
            let mut row = json!({"path":relative,"area":area,"status":status(code),"rev":rev});
            if let Some(m) = metadata.filter(|m| m.is_file()) {
                row["file"] = json!(absolute);
                row["size"] = m.len().into();
            }
            if let Some(old) = from.and_then(|v| rel(v, prefix)) {
                row["from"] = old.into()
            }
            files.push(row);
        };
        if kind == b"?" {
            add("untracked", b'?')
        } else if kind == b"u" {
            add("conflict", b'U')
        } else if let [x, y] = xy {
            if *x != b'.' {
                add("staged", *x)
            }
            if *y != b'.' {
                add("unstaged", *y)
            }
        }
    }
    let rev = version((
        &records,
        files.iter().map(|v| v["rev"].as_str()).collect::<Vec<_>>(),
    ));
    let mut result = json!({"files":files,"total":total,"rev":rev,"truncated":total>files.len()});
    if outside != 0 {
        result["outsideTotal"] = outside.into()
    }
    if let Some(branch) = branch {
        result["branch"] = branch.into()
    }
    Ok(result)
}
pub(super) fn lookup<'a>(snapshot: &'a Value, p: &Value) -> Result<&'a Value, Value> {
    let path = string(p, "path", 4096)?;
    let area = string(p, "area", 32)?;
    let rev = string(p, "rev", 128)?;
    snapshot["files"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["path"] == path && r["area"] == area && r["rev"] == rev)
        .ok_or_else(|| error("changes_stale"))
}
pub(super) fn diff(g: &Git, prefix: &[u8], p: &Value) -> Response {
    let snapshot = read(g, prefix)?;
    let row = lookup(&snapshot, p)?;
    let path = string(row, "path", 4096)?;
    if !local(g.root, path) {
        return Err(error("unsupported"));
    }
    let mut args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--relative",
        "--no-renames",
        "--ignore-submodules=dirty",
        "--unified=3",
    ];
    match row["area"].as_str() {
        Some("staged") => args.push("--cached"),
        Some("conflict") => args.push("HEAD"),
        Some("untracked") => {
            if let Some(size) = row["size"].as_u64().filter(|n| *n > MAX_DIFF as u64) {
                return Err(large(size));
            }
            if !row["file"].is_string() {
                return Err(error("unsupported"));
            }
            args.extend(["--no-index", "--", "/dev/null", path]);
        }
        Some("unstaged") => (),
        _ => return Err(error("unsupported")),
    }
    if row["area"] != "untracked" {
        args.extend(["--", path])
    }
    let raw = g.read(
        &args,
        MAX_DIFF,
        if row["area"] == "untracked" {
            &[0, 1]
        } else {
            &[0]
        },
    )?;
    lookup(&read(g, prefix)?, p)?;
    let mut result = json!({"rev":row["rev"]});
    if let Ok(text) = std::str::from_utf8(&raw) {
        if !text
            .lines()
            .any(|s| s.starts_with("Binary files ") || s == "GIT binary patch")
        {
            result["diff"] = text.find("\n@@ ").map_or("", |at| &text[at + 1..]).into();
            return Ok(result);
        }
    }
    result["binary"] = true.into();
    Ok(result)
}
