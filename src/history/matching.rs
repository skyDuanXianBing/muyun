use std::path::{Path, PathBuf};

/// Capture only server-owned descriptors; resolve filesystem identity in the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub workspace_id: String,
    pub root: PathBuf,
    pub checkout_key: Option<String>,
    pub other_roots: Vec<PathBuf>,
}

fn directory(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || path.to_str()?.chars().any(char::is_control) {
        return None;
    }
    let path = path.canonicalize().ok()?;
    path.is_dir().then_some(path)
}

pub(super) struct Ownership {
    root: PathBuf,
    nested: Vec<PathBuf>,
    include_missing: bool,
}
impl Ownership {
    pub(super) fn new(scope: &Scope) -> Option<Self> {
        let root = directory(&scope.root)?;
        let others: Vec<_> = scope
            .other_roots
            .iter()
            .filter_map(|p| directory(p))
            .filter(|p| p != &root)
            .collect();
        // Normalize in the worker, not the UI or server render loop. Both
        // history_scope and the private reader provide *selected* directories.
        let checkout = |p: &Path| {
            p.ancestors()
                .find(|d| d.join(".git").symlink_metadata().is_ok())
                .map(Path::to_owned)
        };
        let repo = checkout(&root);
        let shared = repo.as_ref().is_some_and(|r| {
            others
                .iter()
                .any(|p| p.starts_with(r) && checkout(p).as_ref() == Some(r))
        });
        Some(Self::partition(root, repo, shared, others))
    }
    fn partition(
        selected: PathBuf,
        repo: Option<PathBuf>,
        shared: bool,
        others: Vec<PathBuf>,
    ) -> Self {
        // One project in this checkout retains the old repo-wide history.
        // With multiple selections, exclude every more specific project.
        // A nested repo (including a linked checkout) is its own boundary.
        let root = repo.filter(|_| !shared).unwrap_or(selected);
        let nested = others
            .into_iter()
            .filter(|p| p != &root && p.starts_with(&root))
            .collect();
        Self {
            root,
            nested,
            include_missing: false,
        }
    }
    // Resume alone needs to distinguish a known record whose original
    // directory vanished from an unknown session. This is never authority to
    // launch: Candidate::check repeats the strict, canonical ownership test.
    #[cfg(unix)]
    pub(super) fn for_resume(scope: &Scope) -> Option<Self> {
        let mut owner = Self::new(scope)?;
        owner.include_missing = true;
        Some(owner)
    }
    pub(super) fn contains(&self, cwd: &Path) -> bool {
        let path = match directory(cwd) {
            Some(path) => path,
            None if self.include_missing
                && cwd.is_absolute()
                && !cwd
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                && !cwd.is_dir() =>
            {
                cwd.to_owned()
            }
            None => return false,
        };
        path.starts_with(&self.root)
            && !self.nested.iter().any(|p| path.starts_with(p))
            && path.ancestors().take_while(|p| *p != self.root).all(|p| {
                match p.join(".git").symlink_metadata() {
                    Ok(_) => false,
                    Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                }
            })
    }
}
