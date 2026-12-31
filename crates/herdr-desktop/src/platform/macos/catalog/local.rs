//! Private UI data only, scoped to the selected local session. Not prefs.set:
//! the page must never be able to replace our authorization or undo records.
use super::*;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
fn path(launch: &Launch) -> Result<PathBuf, Value> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| error("unavailable"))?;
    let file = launch
        .session
        .as_ref()
        .map(|s| format!("named-{s}.json"))
        .unwrap_or_else(|| "default.json".into());
    Ok(home
        .join("Library/Application Support")
        .join(env!("CFBundleIdentifier"))
        .join("sidebar")
        .join(file))
}
fn read(path: &Path) -> Response {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| error("unavailable")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(_) => Err(error("denied")),
    }
}
pub(super) fn get(launch: &Launch) -> Response {
    read(&path(launch)?)
}
pub(super) fn change(launch: &Launch, f: impl FnOnce(&mut Value) -> Response) -> Response {
    transaction(&path(launch)?, f)
}
fn transaction(path: &Path, f: impl FnOnce(&mut Value) -> Response) -> Response {
    let denied = || error("denied");
    let dir = path.parent().ok_or_else(denied)?;
    fs::create_dir_all(dir).map_err(|_| denied())?;
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|_| denied())?;
    lock.try_lock().map_err(|_| error("busy"))?;
    let mut value = read(path)?;
    let result = f(&mut value)?;
    let bytes = serde_json::to_vec(&value).map_err(|_| denied())?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(error("too_large"));
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| denied())?;
    file.write_all(&bytes).map_err(|_| denied())?;
    file.persist(path).map_err(|_| denied())?;
    Ok(result)
}
#[test]
fn keeps_previous_state_on_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test");
    transaction(&path, |v| {
        v["x"] = true.into();
        Ok(Value::Null)
    })
    .unwrap();
    assert!(transaction(&path, |v| {
        v["x"] = false.into();
        Err(error("busy"))
    })
    .is_err());
    assert_eq!(read(&path).unwrap()["x"], true);
    fs::write(&path, "{").unwrap();
    assert!(transaction(&path, |_| Ok(Value::Null)).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
}
