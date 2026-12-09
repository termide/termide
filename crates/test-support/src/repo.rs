use std::path::{Path, PathBuf};

use tempfile::TempDir;

use crate::git;

/// A git repository on `main` in a temporary directory, removed when
/// dropped. Its path is canonical, as `git rev-parse --show-toplevel`
/// reports it: the macOS temp directory sits behind the `/var` ->
/// `/private/var` symlink.
pub struct TempRepo {
    dir: TempDir,
    root: PathBuf,
}

impl TempRepo {
    /// An empty repository, no commit yet.
    #[expect(
        clippy::new_without_default,
        reason = "new() runs git on a fresh temp dir, which a Default impl should not hide"
    )]
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dunce::canonicalize(dir.path()).expect("canonical temp dir");
        git(&root, &["init", "-q", "-b", "main"]);
        Self { dir, root }
    }

    /// The repository's root, its work tree.
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Run [`git`](crate::git) in the repository's root.
    #[track_caller]
    pub fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    /// Write `contents` to `relative`, creating its directories.
    pub fn write(&self, relative: &str, contents: impl AsRef<[u8]>) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create directories");
        }
        std::fs::write(path, contents).expect("write file");
    }

    /// Stage everything and commit it as `message`.
    #[track_caller]
    pub fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    /// The directory guard and the root, for a caller that keeps them apart.
    pub fn into_parts(self) -> (TempDir, PathBuf) {
        (self.dir, self.root)
    }
}
