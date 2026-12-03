//! Suggestions for the path prompts — Open…, `Ctrl+G` and the file manager's
//! "go to path". A path being typed (`/`, `~`, `./`, `../`) completes from
//! its directory; anything else is matched fuzzily against the project's
//! files, walked once in the background when the prompt opens. A URL gets no
//! suggestions. A directory is read on a worker the first time a path names
//! it and kept for as long as the prompt is open, so typing never waits on
//! the disk (or on a mount that stopped answering).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use termide_modal::Suggest;
use termide_ui::fuzzy::{rank, Query};
use termide_ui::{expand_tilde, CompletionItem};

/// Files a project walk collects at most; a bigger tree is cut off there.
const MAX_PROJECT_FILES: usize = 200_000;

/// Suggestions one query yields at most.
const MAX_SUGGESTIONS: usize = 100;

/// A typed path made absolute: `~` is the home directory, a relative path
/// is taken from `base_dir`.
pub(in crate::app) fn resolve_typed_path(input: &str, base_dir: &Path) -> PathBuf {
    let path = expand_tilde(input);
    if path.is_absolute() {
        path
    } else {
        base_dir.join(path)
    }
}

/// What the typed text is, which decides where suggestions come from.
#[derive(Debug, PartialEq, Eq)]
enum Typed {
    Nothing,
    Url,
    Path,
    Name,
}

fn classify(text: &str) -> Typed {
    if text.trim().is_empty() {
        Typed::Nothing
    } else if text.contains("://") {
        Typed::Url
    } else if text.starts_with('/')
        || text.starts_with('~')
        || text.starts_with("./")
        || text.starts_with("../")
        || text == "."
        || text == ".."
    {
        Typed::Path
    } else {
        Typed::Name
    }
}

/// A directory's entries, as names and whether each is a directory (a
/// symlink to one counts): directories first, then by name.
type Entries = Vec<(String, bool)>;

/// A directory's entries, read or being read.
enum Listing {
    Reading(Receiver<Entries>),
    Read(Entries),
}

/// Read `dir`'s entries; none when it cannot be read.
fn read_entries(dir: &Path) -> Entries {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Entries = read
        .filter_map(Result::ok)
        .map(|entry| {
            // The entry's own type needs no `stat` on most systems; only a
            // symlink is followed to see whether it leads to a directory.
            let is_dir = match entry.file_type() {
                Ok(kind) if kind.is_symlink() => entry.path().is_dir(),
                Ok(kind) => kind.is_dir(),
                Err(_) => false,
            };
            (entry.file_name().to_string_lossy().into_owned(), is_dir)
        })
        .collect();
    entries.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    entries
}

pub(in crate::app) struct PathSuggestions {
    /// Where a relative path is taken from.
    base_dir: PathBuf,
    /// The directories typed paths named, read once each on a worker.
    listings: HashMap<PathBuf, Listing>,
    /// The project whose files a name is matched against.
    root: PathBuf,
    /// The project's files relative to `root`, once the walk is in.
    files: Vec<String>,
    walk: Option<Receiver<Vec<String>>>,
    cancel: Arc<AtomicBool>,
}

impl PathSuggestions {
    /// Start walking `root` for its files; relative paths complete from
    /// `base_dir`.
    pub(in crate::app) fn new(base_dir: PathBuf, root: PathBuf) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let walk_root = root.clone();
        let walk_cancel = Arc::clone(&cancel);
        let spawned = std::thread::Builder::new()
            .name("project-files".into())
            .spawn(move || {
                let files =
                    termide_walk::project_files(&walk_root, &walk_cancel, MAX_PROJECT_FILES);
                let _ = tx.send(files);
            });
        if let Err(e) = spawned {
            log::warn!("Could not walk the project for file suggestions: {e}");
        }
        Self {
            base_dir,
            listings: HashMap::new(),
            root,
            files: Vec::new(),
            walk: Some(rx),
            cancel,
        }
    }

    /// The entries of `dir` once read; a directory not asked for before is
    /// set to be read on a worker, and suggests nothing until it is.
    fn entries(&mut self, dir: PathBuf) -> Option<&Entries> {
        let listing = self.listings.entry(dir).or_insert_with_key(|dir| {
            let (tx, rx) = mpsc::channel();
            let dir = dir.clone();
            let spawned = std::thread::Builder::new()
                .name("path-suggestions".into())
                .spawn(move || {
                    let _ = tx.send(read_entries(&dir));
                });
            match spawned {
                Ok(_) => Listing::Reading(rx),
                Err(e) => {
                    log::warn!("Could not read a directory for path suggestions: {e}");
                    Listing::Read(Vec::new())
                }
            }
        });
        match listing {
            Listing::Read(entries) => Some(entries),
            Listing::Reading(_) => None,
        }
    }

    /// Entries of the directory the text names up to its last `/`, fuzzily
    /// matched on the part after it; directories first, then by name.
    fn complete_path(&mut self, text: &str) -> Vec<CompletionItem> {
        // `~`, `.` and `..` alone name a directory: list it.
        let (dir_part, name_part) = match text.rfind('/') {
            Some(i) => (text[..=i].to_string(), &text[i + 1..]),
            None => (format!("{text}/"), ""),
        };
        let dir = resolve_typed_path(&dir_part, &self.base_dir);
        let Some(entries) = self.entries(dir) else {
            return Vec::new();
        };
        let mut query = Query::fuzzy(name_part);
        rank(entries.iter().map(|(name, _)| query.score(name)))
            .into_iter()
            .take(MAX_SUGGESTIONS)
            .map(|i| {
                let (name, is_dir) = &entries[i];
                let matched = query.positions(name).unwrap_or_default();
                let label = if *is_dir {
                    format!("{name}/")
                } else {
                    name.clone()
                };
                CompletionItem::new(format!("{dir_part}{label}"))
                    .with_label(label)
                    .with_matched(matched)
            })
            .collect()
    }

    /// The project's files that fuzzily match `text`, best first, as
    /// absolute paths labelled relative to the project.
    fn match_files(&self, text: &str) -> Vec<CompletionItem> {
        let mut query = Query::fuzzy_path(text);
        rank(self.files.iter().map(|file| query.score(file)))
            .into_iter()
            .take(MAX_SUGGESTIONS)
            .map(|i| {
                let file = &self.files[i];
                CompletionItem::new(self.root.join(file).display().to_string())
                    .with_label(file.clone())
                    .with_matched(query.positions(file).unwrap_or_default())
            })
            .collect()
    }
}

impl Suggest for PathSuggestions {
    fn suggest(&mut self, text: &str) -> Vec<CompletionItem> {
        match classify(text) {
            Typed::Nothing | Typed::Url => Vec::new(),
            Typed::Path => self.complete_path(text),
            Typed::Name => self.match_files(text),
        }
    }

    fn poll(&mut self) -> bool {
        let mut landed = false;
        for listing in self.listings.values_mut() {
            if let Listing::Reading(rx) = listing {
                match rx.try_recv() {
                    Ok(entries) => {
                        *listing = Listing::Read(entries);
                        landed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => *listing = Listing::Read(Vec::new()),
                }
            }
        }
        let Some(walk) = self.walk.as_ref() else {
            return landed;
        };
        match walk.try_recv() {
            Ok(files) => {
                self.files = files;
                self.walk = None;
                true
            }
            Err(TryRecvError::Empty) => landed,
            Err(TryRecvError::Disconnected) => {
                self.walk = None;
                landed
            }
        }
    }
}

impl Drop for PathSuggestions {
    /// A prompt closed before the walk finished stops it.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "src/main.rs",
            "src/panel/lib.rs",
            "Cargo.toml",
            "docs/guide.md",
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        dir
    }

    /// Suggestions once the background walk is in.
    fn walked(root: &Path, base_dir: &Path) -> PathSuggestions {
        let mut suggestions = PathSuggestions::new(base_dir.to_path_buf(), root.to_path_buf());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !suggestions.poll() {
            assert!(std::time::Instant::now() < deadline, "walk timed out");
            std::thread::yield_now();
        }
        suggestions
    }

    /// Suggestions for a path once its directory is read.
    fn settled(suggestions: &mut PathSuggestions, text: &str) -> Vec<CompletionItem> {
        let first = suggestions.suggest(text);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while suggestions
            .listings
            .values()
            .any(|listing| matches!(listing, Listing::Reading(_)))
        {
            assert!(std::time::Instant::now() < deadline, "read timed out");
            suggestions.poll();
            std::thread::yield_now();
        }
        let items = suggestions.suggest(text);
        if !first.is_empty() {
            assert_eq!(values(&first), values(&items), "a read directory is kept");
        }
        items
    }

    fn values(items: &[CompletionItem]) -> Vec<&str> {
        items.iter().map(|i| i.value.as_str()).collect()
    }

    #[test]
    fn classifies_what_is_typed() {
        assert_eq!(classify(" "), Typed::Nothing);
        assert_eq!(classify("https://example.com"), Typed::Url);
        assert_eq!(classify("postgres://db/x"), Typed::Url);
        for path in ["/etc", "~", "~/x", "./a", "../b", ".", ".."] {
            assert_eq!(classify(path), Typed::Path, "{path}");
        }
        assert_eq!(classify("src/main"), Typed::Name);
        assert_eq!(classify(".gitignore"), Typed::Name);
    }

    #[test]
    fn a_name_matches_project_files_fuzzily_as_absolute_paths() {
        let dir = project();
        let root = dir.path();
        let mut suggestions = walked(root, root);
        let items = suggestions.suggest("panlib");
        assert_eq!(
            values(&items),
            [root.join("src/panel/lib.rs").display().to_string()]
        );
        assert_eq!(items[0].label, "src/panel/lib.rs");
        assert!(!items[0].matched.is_empty());
        assert!(suggestions.suggest("https://x.org").is_empty());
    }

    #[test]
    fn a_path_completes_from_its_directory_directories_first() {
        let dir = project();
        let root = dir.path();
        let mut suggestions = walked(root, &root.join("docs"));

        let absolute = format!("{}/", root.display());
        // A directory is read on a worker: nothing until it is.
        assert!(suggestions.suggest(&absolute).is_empty());
        let items = settled(&mut suggestions, &absolute);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["docs/", "src/", "Cargo.toml"]);
        assert_eq!(items[0].value, format!("{absolute}docs/"));

        // Relative to the base directory, keeping the typed form.
        let items = settled(&mut suggestions, "../sr");
        assert_eq!(values(&items), ["../src/"]);
        assert_eq!(values(&settled(&mut suggestions, "./")), ["./guide.md"]);

        // Read once: a file added later is not seen while the prompt is open.
        std::fs::write(root.join("docs/later.md"), "").unwrap();
        assert_eq!(values(&suggestions.suggest("./")), ["./guide.md"]);
        assert!(!suggestions.poll());
    }

    #[test]
    fn typed_paths_resolve_home_and_relative() {
        let base = Path::new("/base");
        assert_eq!(resolve_typed_path("a/b", base), Path::new("/base/a/b"));
        assert_eq!(resolve_typed_path("/abs", base), Path::new("/abs"));
        if let Some(home) = dirs::home_dir() {
            assert_eq!(resolve_typed_path("~/x", base), home.join("x"));
        }
    }
}
