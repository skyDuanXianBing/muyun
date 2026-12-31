use super::*;
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn private(p: &Path) {
    fs::DirBuilder::new().mode(0o700).create(p).unwrap()
}
fn make(p: &Path) -> File {
    let mut file = File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(p)
        .unwrap();
    file.write_all(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
    file
}
fn fixture() -> (Fixture, TranscriptFile, File) {
    let base = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("mu-{:x}", RandomState::new().hash_one(1)));
    private(&base);
    let dir = base.join("draft-aB3d9x");
    private(&dir);
    let lease = make(&dir.join(".active"));
    lease.lock().unwrap();
    let path = dir.join("file-k8Z9Ta.png");
    make(&path);
    let item = TranscriptFile {
        path: path.to_str().unwrap().into(),
        mime: "image/png".into(),
        size: 16,
        name: "示例 #1.png".into(),
    };
    (Fixture(base), item, lease)
}
#[test]
fn caller_paths_expired_leases_and_replacements_are_rejected() {
    let (root, mut item, lock) = fixture();
    let old = admit(&root.0, &item).unwrap();
    let p = PathBuf::from(&item.path);
    let other = p.with_file_name("file-other0.png");
    fs::rename(&p, &other).unwrap();
    make(&p);
    assert_eq!(old.check(), Err(EXPIRED));
    fs::remove_file(&p).unwrap();
    symlink(&other, &p).unwrap();
    assert!(admit(&root.0, &item).is_err());
    item.path = other.to_str().unwrap().into();
    assert!(admit(&root.0, &item).is_ok());
    item.mime = "image/jpeg".into();
    assert_eq!(admit(&root.0, &item).err(), Some(TYPE));
    item.mime = "image/png".into();
    item.size = LIMIT + 1;
    assert_eq!(admit(&root.0, &item).err(), Some("too_large"));
    item.size = 16;
    drop(lock);
    assert_eq!(admit(&root.0, &item).err(), Some(EXPIRED));
}
#[test]
fn only_owned_bridge_files_are_removed() {
    let (root, item, _lock) = fixture();
    let pinned = admit(&root.0, &item).unwrap();
    let dir = root.0.join("clipboard");
    private(&dir);
    let existing = dir.join("image.png");
    make(&existing);
    let copy = bridge_copy(&dir, &pinned).unwrap();
    let own = copy.0.path.clone();
    assert_eq!(own.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    drop(copy);
    assert!(!own.exists());
    assert!(existing.exists());
    let p = admit(&root.0, &item).unwrap();
    let copy = bridge_copy(&dir, &p).unwrap();
    let path = copy.0.path.clone();
    fs::remove_file(&path).unwrap();
    make(&path);
    drop(copy);
    assert!(path.exists());
    assert!(existing.exists());
}
