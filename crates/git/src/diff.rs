use anyhow::Result;
use similar::TextDiff;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// How long one line diff may run before `similar` settles for a coarser
/// result: a huge rewrite then marks more lines than it strictly has to,
/// instead of keeping a core busy for seconds.
const DIFF_DEADLINE: Duration = Duration::from_millis(500);

/// How long the character diff of one line may run before it is given up. It
/// runs on the UI thread, while the editor draws the line.
const INLINE_DIFF_DEADLINE: Duration = Duration::from_millis(10);

/// The longest line, its original and current text together in bytes, that
/// gets a character diff: past it even reading the line through costs a
/// noticeable part of a frame.
const INLINE_DIFF_MAX_BYTES: usize = 100_000;

/// Lines this short together, in bytes, are diffed without a deadline: they
/// take a few milliseconds at worst, and a busy machine must not cost them
/// their inline changes.
const INLINE_DIFF_ALWAYS_BYTES: usize = 1_000;

/// How many lines' character diffs are kept, well over what a screen shows.
const INLINE_DIFFS_KEPT: usize = 512;

/// Result of async git diff load operation
#[derive(Debug)]
pub struct GitDiffAsyncResult {
    /// File path this result is for
    pub file_path: PathBuf,
    /// Original content from HEAD (None if error or file not in HEAD)
    pub original_content: Option<String>,
    /// The index's version of the file (None when the index has none)
    pub index_content: Option<String>,
    /// The text diffed against git's original, already diffed on the
    /// worker; `None` when git has no original for the file.
    pub line_diff: Option<LineDiff>,
}

impl GitDiffAsyncResult {
    /// The result for `current` against git's `original` and `index`,
    /// diffed here: the background load calls it on its thread.
    pub fn new(
        file_path: PathBuf,
        original_content: Option<String>,
        index_content: Option<String>,
        current: &str,
    ) -> Self {
        let original_content = original_content.map(lf_line_breaks);
        let index_content = index_content.map(lf_line_breaks);
        let line_diff = original_content
            .as_deref()
            .map(|original| LineDiff::compute(original, index_content.as_deref(), current));
        Self {
            file_path,
            original_content,
            index_content,
            line_diff,
        }
    }
}

/// Load original content from HEAD in a background thread and diff the text
/// `current` gives against it there too; `current` is called on the thread,
/// so a snapshot of a rope turns into a string off the UI thread.
/// Returns a receiver that will receive the result.
pub fn load_original_async(
    file_path: PathBuf,
    current: impl FnOnce() -> String + Send + 'static,
) -> mpsc::Receiver<GitDiffAsyncResult> {
    let (tx, rx) = mpsc::channel();

    std::thread::spawn(move || {
        let original_content = crate::command::head_file_content(&file_path);
        let index_content = original_content
            .as_ref()
            .and_then(|_| crate::lines::index_file_content(&file_path));
        let current = if original_content.is_some() {
            current()
        } else {
            String::new()
        };
        let _ = tx.send(GitDiffAsyncResult::new(
            file_path,
            original_content,
            index_content,
            &current,
        ));
    });

    rx
}

/// `content` with its CRLF line breaks made LF, as the editor's buffer holds
/// them: a file committed with CRLF, or checked out with them, would
/// otherwise differ on every line.
fn lf_line_breaks(content: String) -> String {
    if content.contains("\r\n") {
        content.replace("\r\n", "\n")
    } else {
        content
    }
}

/// A line diff of `old` against `new`, cut short at [`DIFF_DEADLINE`].
fn diff_lines<'a>(old: &'a str, new: &'a str) -> TextDiff<'a, 'a, 'a, str> {
    TextDiff::configure()
        .deadline(Instant::now() + DIFF_DEADLINE)
        .diff_lines(old, new)
}

/// The markers one text gets against an original and an index: what
/// [`GitDiffCache`] shows, computed apart from it so a worker can do it.
#[derive(Debug, Clone, Default)]
pub struct LineDiff {
    statuses: HashMap<usize, LineStatus>,
    deleted_after: HashMap<usize, usize>,
    modified_mapping: HashMap<usize, usize>,
    unstaged_lines: HashSet<usize>,
    unstaged_deletions: HashSet<usize>,
    /// The [`GitDiffCache`] base this was diffed against, to drop a result
    /// whose base has changed since; see [`DiffBase`].
    generation: u64,
}

impl LineDiff {
    /// Diff `current` against `original`, and against `index` (`None`
    /// reading as empty) to tell staged changes from the rest.
    fn compute(original: &str, index: Option<&str>, current: &str) -> Self {
        let result = compute_line_statuses_from_textdiff(&diff_lines(original, current));
        let staged =
            compute_line_statuses_from_textdiff(&diff_lines(index.unwrap_or_default(), current));
        Self {
            statuses: result.statuses,
            deleted_after: result.deleted_after,
            modified_mapping: result.modified_mapping,
            unstaged_lines: staged.statuses.into_keys().collect(),
            unstaged_deletions: staged.deleted_after.into_keys().collect(),
            generation: 0,
        }
    }
}

/// What a [`GitDiffCache`] diffs a text against, taken out of it to diff on
/// another thread: shares the cache's strings, so taking it is cheap.
#[derive(Debug, Clone)]
pub struct DiffBase {
    original: Option<Arc<str>>,
    index: Option<Arc<str>>,
    generation: u64,
}

impl DiffBase {
    /// Diff `current` against this base; apply the result with
    /// [`GitDiffCache::apply_line_diff`].
    pub fn diff(&self, current: &str) -> LineDiff {
        let mut diff = match self.original.as_deref() {
            Some(original) => LineDiff::compute(original, self.index.as_deref(), current),
            None => LineDiff::default(),
        };
        diff.generation = self.generation;
        diff
    }
}

/// Diff the text `current` gives against `base` on a background thread.
pub fn diff_async(
    base: DiffBase,
    current: impl FnOnce() -> String + Send + 'static,
) -> mpsc::Receiver<LineDiff> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(base.diff(&current()));
    });
    rx
}

/// What [`GitDiffCache::apply_async_result`] did with the markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncApplied {
    /// They are the result's, or cleared for a file with no original.
    Markers,
    /// Git has no original but a fallback is there: the text has to be
    /// diffed against it again.
    NeedsDiff,
}

/// Git diff status for a line in a file
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    /// Line unchanged from HEAD
    Unchanged,
    /// Line added (not in HEAD)
    Added,
    /// Line modified (changed from HEAD)
    Modified,
    /// Lines deleted after this line
    DeletedAfter,
}

/// Type of inline (character-level) change within a line
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineChangeType {
    /// Text unchanged
    Unchanged,
    /// Text deleted (from original, show with red background)
    Deleted,
    /// Text inserted (in current, show with green background)
    Inserted,
}

/// A segment of inline change within a modified line
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineChange {
    /// Type of change
    pub change_type: InlineChangeType,
    /// The text content
    pub text: String,
}

/// Compute character-level diff between two lines.
/// Returns a list of InlineChange segments, or `None` for lines too long to
/// diff while drawing: past [`INLINE_DIFF_MAX_BYTES`], or too different to be
/// done by [`INLINE_DIFF_DEADLINE`]. What `similar` has by then is the rest
/// of the old line followed by the rest of the new one, which drawn inline
/// would push the text being edited off the screen.
pub fn compute_inline_diff(original: &str, current: &str) -> Option<Vec<InlineChange>> {
    use similar::ChangeTag;

    let bytes = original.len() + current.len();
    if bytes > INLINE_DIFF_MAX_BYTES {
        return None;
    }
    let diff = if bytes <= INLINE_DIFF_ALWAYS_BYTES {
        TextDiff::from_chars(original, current)
    } else {
        let deadline = Instant::now() + INLINE_DIFF_DEADLINE;
        let diff = TextDiff::configure()
            .deadline(deadline)
            .diff_chars(original, current);
        if Instant::now() >= deadline {
            return None;
        }
        diff
    };
    let mut changes = Vec::new();

    // Collect all changes, merging consecutive same-type changes
    let mut current_type: Option<InlineChangeType> = None;
    let mut current_text = String::new();

    for change in diff.iter_all_changes() {
        let change_type = match change.tag() {
            ChangeTag::Equal => InlineChangeType::Unchanged,
            ChangeTag::Delete => InlineChangeType::Deleted,
            ChangeTag::Insert => InlineChangeType::Inserted,
        };

        if Some(change_type) == current_type {
            // Same type, append to current segment
            current_text.push_str(change.value());
        } else {
            // Different type, save previous segment and start new one
            if let Some(ct) = current_type {
                if !current_text.is_empty() {
                    changes.push(InlineChange {
                        change_type: ct,
                        text: std::mem::take(&mut current_text),
                    });
                }
            }
            current_type = Some(change_type);
            current_text = change.value().to_string();
        }
    }

    // Don't forget the last segment
    if let Some(ct) = current_type {
        if !current_text.is_empty() {
            changes.push(InlineChange {
                change_type: ct,
                text: current_text,
            });
        }
    }

    Some(changes)
}

/// The character diff of one line, with what it was made from.
#[derive(Debug, Clone)]
struct InlineDiff {
    generation: u64,
    original_idx: usize,
    current: String,
    /// `None`: the lines were too long to diff, not to be tried again.
    changes: Option<Arc<[InlineChange]>>,
}

/// Cache for git diff results for a single file
#[derive(Debug, Clone)]
pub struct GitDiffCache {
    /// Map of line number (0-based) to status
    line_statuses: HashMap<usize, LineStatus>,
    /// Map of line numbers to count of deleted lines after them (line_idx -> deletion_count)
    deleted_after_lines: HashMap<usize, usize>,
    /// Mapping of current line index -> original line index (for Modified lines)
    modified_line_mapping: HashMap<usize, usize>,
    /// Timestamp when diff was last fetched
    last_updated: std::time::Instant,
    /// Original content from HEAD (for in-memory diff)
    original_content: Option<Arc<str>>,
    /// What to diff against when git has no original for the file — it is
    /// outside a repository, or ignored: a base another version control
    /// system gave. Git's own original always comes first.
    fallback_original: Option<Arc<str>>,
    /// Whether `original_content` came from git.
    original_from_git: bool,
    /// The index's version of the file, to tell staged changes from the
    /// rest; `None` reads as an empty index version, so nothing is staged.
    index_content: Option<Arc<str>>,
    /// Lines that differ from the index's version: a change against HEAD on
    /// any other line is staged.
    unstaged_lines: HashSet<usize>,
    /// Lines with a removal after them against the index's version.
    unstaged_deletions: HashSet<usize>,
    /// Bumped whenever the original or the index changes, so a diff made on
    /// another thread against the earlier ones is dropped.
    generation: u64,
    /// The character diffs of the lines drawn, by line: every frame asks for
    /// them, and a click has to see the line as it was drawn, which a diff
    /// near its deadline would not settle the same way twice.
    inline_diffs: RefCell<HashMap<usize, InlineDiff>>,
}

impl Default for GitDiffCache {
    fn default() -> Self {
        Self::new()
    }
}

impl GitDiffCache {
    /// Create new git diff cache for a file; its original comes from
    /// [`load_original_async`] or the setters.
    pub fn new() -> Self {
        Self {
            line_statuses: HashMap::new(),
            deleted_after_lines: HashMap::new(),
            modified_line_mapping: HashMap::new(),
            last_updated: std::time::Instant::now(),
            original_content: None,
            fallback_original: None,
            original_from_git: false,
            index_content: None,
            unstaged_lines: HashSet::new(),
            unstaged_deletions: HashSet::new(),
            generation: 0,
            inline_diffs: RefCell::default(),
        }
    }

    /// Take what git gave as the original, the fallback where git gave none.
    fn take_original(&mut self, from_git: Option<String>) {
        self.original_from_git = from_git.is_some();
        self.original_content = from_git
            .map(|content| Arc::from(lf_line_breaks(content)))
            .or_else(|| self.fallback_original.clone());
        self.generation += 1;
    }

    /// Diff against `content` while git has no original for the file;
    /// `None` takes the fallback back. Recompute with
    /// [`Self::update_from_buffer`] afterwards.
    pub fn set_fallback_original(&mut self, content: Option<String>) {
        let content: Option<Arc<str>> = content.map(|c| Arc::from(lf_line_breaks(c)));
        if !self.original_from_git {
            self.original_content = content.clone();
            self.generation += 1;
        }
        self.fallback_original = content;
    }

    /// Whether the original diffed against is the fallback.
    pub fn diffs_against_fallback(&self) -> bool {
        !self.original_from_git && self.fallback_original.is_some()
    }

    /// Seed the HEAD-side content directly instead of reading it from git.
    /// Lets callers compute an in-memory diff via [`Self::update_from_buffer`]
    /// without invoking git (also used to set up deterministic tests).
    pub fn set_original_content(&mut self, content: Option<String>) {
        self.original_from_git = content.is_some();
        self.original_content = content.map(|c| Arc::from(lf_line_breaks(c)));
        self.generation += 1;
    }

    /// Whether there is an original to diff against, from git or the
    /// fallback.
    pub fn has_original(&self) -> bool {
        self.original_content.is_some()
    }

    /// What a text is diffed against now, to diff it on another thread
    /// ([`DiffBase::diff`], [`diff_async`]).
    pub fn diff_base(&self) -> DiffBase {
        DiffBase {
            original: self.original_content.clone(),
            index: self.index_content.clone(),
            generation: self.generation,
        }
    }

    /// Take the markers of a diff made against [`Self::diff_base`]; one
    /// made against an original or index replaced since is dropped.
    /// Returns whether the markers were taken.
    pub fn apply_line_diff(&mut self, diff: LineDiff) -> bool {
        if diff.generation != self.generation {
            return false;
        }
        self.set_markers(diff);
        true
    }

    fn set_markers(&mut self, diff: LineDiff) {
        self.line_statuses = diff.statuses;
        self.deleted_after_lines = diff.deleted_after;
        self.modified_line_mapping = diff.modified_mapping;
        self.unstaged_lines = diff.unstaged_lines;
        self.unstaged_deletions = diff.unstaged_deletions;
        self.last_updated = std::time::Instant::now();
    }

    /// Update git diff by comparing buffer content with the original; a
    /// file whose original is not known yet gets no markers. This diffs on
    /// the calling thread: the editor diffs on a worker instead
    /// ([`diff_async`]).
    pub fn update_from_buffer(&mut self, current_content: &str) -> Result<()> {
        // original may be "" for files not yet committed — all lines show as Added
        let diff = self.diff_base().diff(current_content);
        self.set_markers(diff);
        Ok(())
    }

    /// Get status for a specific line (0-based index)
    pub fn get_line_status(&self, line: usize) -> LineStatus {
        self.line_statuses
            .get(&line)
            .copied()
            .unwrap_or(LineStatus::Unchanged)
    }

    /// Check if line has a deletion marker after it
    pub fn has_deletion_marker(&self, line: usize) -> bool {
        self.deleted_after_lines.contains_key(&line)
    }

    /// Get count of deleted lines after the given line
    pub fn get_deletion_count(&self, line: usize) -> usize {
        self.deleted_after_lines.get(&line).copied().unwrap_or(0)
    }

    /// Get total number of lines with deletion markers.
    ///
    /// This is O(1) - simply returns the number of entries in the map.
    /// Used for virtual line count calculation.
    pub fn deletion_marker_count(&self) -> usize {
        self.deleted_after_lines.len()
    }

    /// Get original line content from HEAD by original line index
    /// Returns None if original content is not loaded or line doesn't exist
    fn get_original_line_by_idx(&self, original_idx: usize) -> Option<&str> {
        let original = self.original_content.as_deref()?;
        original.lines().nth(original_idx)
    }

    /// The inline diff of a modified line, computed once per text of it.
    /// Returns None if line is not modified, original is not available, or
    /// the line is too long to diff (see [`compute_inline_diff`])
    pub fn get_inline_diff(
        &self,
        line_idx: usize,
        current_text: &str,
    ) -> Option<Arc<[InlineChange]>> {
        // Only compute for modified lines
        if self.get_line_status(line_idx) != LineStatus::Modified {
            return None;
        }

        // Get the original line index from the mapping
        let original_idx = *self.modified_line_mapping.get(&line_idx)?;
        if current_text.len() > INLINE_DIFF_MAX_BYTES {
            return None;
        }
        let mut kept = self.inline_diffs.borrow_mut();
        if let Some(diff) = kept.get(&line_idx) {
            if diff.generation == self.generation
                && diff.original_idx == original_idx
                && diff.current == current_text
            {
                return diff.changes.clone();
            }
        }

        let original_line = self.get_original_line_by_idx(original_idx)?;
        let changes: Option<Arc<[InlineChange]>> =
            compute_inline_diff(original_line, current_text).map(Arc::from);
        if kept.len() >= INLINE_DIFFS_KEPT {
            kept.clear();
        }
        kept.insert(
            line_idx,
            InlineDiff {
                generation: self.generation,
                original_idx,
                current: current_text.to_string(),
                changes: changes.clone(),
            },
        );
        changes
    }

    /// Take the result of [`load_original_async`]: git's original and index,
    /// and the markers diffed against them on the worker. Where git has no
    /// original the fallback, if any, stays, and the text has to be diffed
    /// against it again ([`AsyncApplied::NeedsDiff`]).
    pub fn apply_async_result(&mut self, async_result: GitDiffAsyncResult) -> AsyncApplied {
        self.take_original(async_result.original_content);
        self.index_content = async_result.index_content.map(Arc::from);
        match async_result.line_diff {
            Some(diff) => {
                self.set_markers(diff);
                AsyncApplied::Markers
            }
            None if self.original_content.is_some() => AsyncApplied::NeedsDiff,
            None => {
                self.set_markers(LineDiff::default());
                AsyncApplied::Markers
            }
        }
    }

    /// Seed the index's version directly instead of reading it from git;
    /// recompute with [`Self::update_from_buffer`] afterwards.
    pub fn set_index_content(&mut self, content: Option<String>) {
        self.index_content = content.map(|c| Arc::from(lf_line_breaks(c)));
        self.generation += 1;
    }

    /// Whether the change against HEAD on `line` is staged: the index's
    /// version has the line as it stands.
    pub fn is_staged(&self, line: usize) -> bool {
        self.original_from_git
            && self.get_line_status(line) != LineStatus::Unchanged
            && !self.unstaged_lines.contains(&line)
    }

    /// Whether the removal marked after `line` is staged.
    pub fn is_deletion_staged(&self, line: usize) -> bool {
        self.original_from_git
            && self.has_deletion_marker(line)
            && !self.unstaged_deletions.contains(&line)
    }

    /// Whether `lines` show a change the index does not have yet.
    pub fn has_unstaged(&self, lines: RangeInclusive<usize>) -> bool {
        self.original_from_git
            && lines.into_iter().any(|line| {
                self.unstaged_lines.contains(&line) || self.unstaged_deletions.contains(&line)
            })
    }

    /// Whether `lines` show a staged change.
    pub fn has_staged(&self, lines: RangeInclusive<usize>) -> bool {
        lines
            .into_iter()
            .any(|line| self.is_staged(line) || self.is_deletion_staged(line))
    }

    /// The lines changes against HEAD begin on, in order: a run of changed
    /// lines begins once, a removal on the line it is marked after.
    pub fn change_starts(&self) -> Vec<usize> {
        let marked = |line: usize| {
            self.line_statuses.contains_key(&line) || self.deleted_after_lines.contains_key(&line)
        };
        let mut starts: Vec<usize> = self
            .line_statuses
            .keys()
            .chain(self.deleted_after_lines.keys())
            .copied()
            .filter(|&line| line == 0 || !marked(line - 1))
            .collect();
        starts.sort_unstable();
        starts.dedup();
        starts
    }
}

/// Result of computing line statuses from diff
struct DiffResult {
    statuses: HashMap<usize, LineStatus>,
    deleted_after: HashMap<usize, usize>,
    modified_mapping: HashMap<usize, usize>,
}

/// Compute line statuses from TextDiff (similar crate)
fn compute_line_statuses_from_textdiff<'a>(diff: &TextDiff<'a, 'a, 'a, str>) -> DiffResult {
    let mut statuses = HashMap::new();
    let mut deleted_after = HashMap::new();
    let mut modified_mapping = HashMap::new();

    // Process changes tracking both old and new line indices
    let changes: Vec<_> = diff.iter_all_changes().collect();
    let mut i = 0;
    let mut new_idx = 0;
    let mut old_idx = 0;

    while i < changes.len() {
        use similar::ChangeTag;

        match changes[i].tag() {
            ChangeTag::Equal => {
                // Unchanged line - increment both counters
                new_idx += 1;
                old_idx += 1;
                i += 1;
            }
            ChangeTag::Delete => {
                // Count consecutive deletions
                let mut delete_count = 0;
                let delete_start_old = old_idx;
                while i + delete_count < changes.len()
                    && changes[i + delete_count].tag() == ChangeTag::Delete
                {
                    delete_count += 1;
                }

                // Count consecutive inserts immediately after the deletions
                let mut insert_count = 0;
                while i + delete_count + insert_count < changes.len()
                    && changes[i + delete_count + insert_count].tag() == ChangeTag::Insert
                {
                    insert_count += 1;
                }

                // Pair deletes with inserts as Modified lines
                let paired = delete_count.min(insert_count);
                for p in 0..paired {
                    statuses.insert(new_idx, LineStatus::Modified);
                    modified_mapping.insert(new_idx, delete_start_old + p);
                    new_idx += 1;
                    old_idx += 1;
                }

                // Remaining unpaired deletes → deletion marker
                let unpaired_deletes = delete_count - paired;
                if unpaired_deletes > 0 {
                    old_idx += unpaired_deletes;
                    let marker_line_idx = if new_idx > 0 { new_idx - 1 } else { 0 };
                    deleted_after.insert(marker_line_idx, unpaired_deletes);
                }

                // Remaining unpaired inserts → Added lines
                let unpaired_inserts = insert_count - paired;
                for _ in 0..unpaired_inserts {
                    statuses.insert(new_idx, LineStatus::Added);
                    new_idx += 1;
                }

                i += delete_count + insert_count;
            }
            ChangeTag::Insert => {
                // Pure insertion - only new index increments
                statuses.insert(new_idx, LineStatus::Added);
                new_idx += 1;
                i += 1;
            }
        }
    }

    DiffResult {
        statuses,
        deleted_after,
        modified_mapping,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cache whose only line went from `original` to `current`.
    fn one_line_changed(original: &str, current: &str) -> GitDiffCache {
        let mut cache = GitDiffCache::new();
        cache.set_original_content(Some(original.to_string()));
        cache.update_from_buffer(current).unwrap();
        cache
    }

    /// `len` characters with no order to them, others for another `seed`.
    fn noise(len: usize, mut seed: u64) -> String {
        (0..len)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                char::from(b'a' + ((seed >> 40) % 26) as u8)
            })
            .collect()
    }

    #[test]
    fn a_long_rewritten_line_is_given_up_at_the_deadline() {
        // Without the deadline this takes seconds even in a release build.
        let (original, current) = (noise(40_000, 1), noise(40_000, 99));
        let cache = one_line_changed(&original, &current);
        let started = Instant::now();
        assert!(cache.get_inline_diff(0, &current).is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(cache.get_line_status(0), LineStatus::Modified);
        assert!(
            cache.inline_diffs.borrow().contains_key(&0),
            "the next frame does not try again"
        );
    }

    #[test]
    fn a_line_past_the_length_limit_is_marked_but_not_diffed() {
        let original = "a".repeat(INLINE_DIFF_MAX_BYTES / 2);
        let current = format!("{original}b");
        let cache = one_line_changed(&original, &current);
        assert_eq!(cache.get_line_status(0), LineStatus::Modified);
        assert!(cache.get_inline_diff(0, &current).is_none());
    }

    #[test]
    fn an_inline_diff_is_kept_until_the_line_or_the_original_changes() {
        let mut cache = one_line_changed("one", "two");
        let drawn = cache.get_inline_diff(0, "two").unwrap();
        let again = cache.get_inline_diff(0, "two").unwrap();
        assert!(Arc::ptr_eq(&drawn, &again));

        // The text is ahead of the markers while they are diffed anew.
        let typed = cache.get_inline_diff(0, "twos").unwrap();
        assert_eq!(typed[..], compute_inline_diff("one", "twos").unwrap()[..]);

        cache.set_original_content(Some("three".to_string()));
        cache.update_from_buffer("twos").unwrap();
        let rebased = cache.get_inline_diff(0, "twos").unwrap();
        assert_eq!(
            rebased[..],
            compute_inline_diff("three", "twos").unwrap()[..]
        );
    }

    #[test]
    fn crlf_line_breaks_alone_are_no_change() {
        // Committed with CRLF; the editor's buffer holds LF.
        let mut cache = GitDiffCache::new();
        cache.set_original_content(Some("one\r\ntwo\r\nthree\r\n".into()));
        cache.set_index_content(Some("one\r\ntwo\r\nthree\r\n".into()));
        cache.update_from_buffer("one\nTWO\nthree\n").unwrap();
        assert_eq!(cache.get_line_status(0), LineStatus::Unchanged);
        assert_eq!(cache.get_line_status(1), LineStatus::Modified);
        assert_eq!(cache.get_line_status(2), LineStatus::Unchanged);
        assert!(!cache.has_unstaged(0..=0) && cache.has_unstaged(1..=1));
    }

    #[test]
    fn a_crlf_blob_matches_the_lf_text_diffed_on_the_worker() {
        // Committed with CRLF; the worker diffs the buffer's LF text.
        let path = PathBuf::from("/nonexistent/a.txt");
        let mut cache = GitDiffCache::new();
        let result = GitDiffAsyncResult::new(
            path,
            Some("one\r\ntwo\r\n".into()),
            Some("one\r\ntwo\r\n".into()),
            "one\ntwo\n",
        );
        assert_eq!(cache.apply_async_result(result), AsyncApplied::Markers);
        assert_eq!(cache.get_line_status(0), LineStatus::Unchanged);
        assert_eq!(cache.get_line_status(1), LineStatus::Unchanged);
        assert!(!cache.has_unstaged(0..=1));
    }

    #[test]
    fn test_compute_line_statuses_from_textdiff_added() {
        let original = "line1\nline2\nline3\n";
        let current = "line1\nline2\nnew line\nline3\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // Line at index 2 should be Added (0-indexed: "new line")
        assert_eq!(result.statuses.get(&2), Some(&LineStatus::Added));
        // No deletions
        assert!(result.deleted_after.is_empty());
    }

    #[test]
    fn test_compute_line_statuses_from_textdiff_modified() {
        let original = "line1\noriginal line\nline3\n";
        let current = "line1\nmodified line\nline3\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // Line at index 1 should be Modified (0-indexed)
        assert_eq!(result.statuses.get(&1), Some(&LineStatus::Modified));
        assert!(result.deleted_after.is_empty());
        // Mapping should show new_idx 1 -> old_idx 1
        assert_eq!(result.modified_mapping.get(&1), Some(&1));
    }

    #[test]
    fn test_compute_line_statuses_from_textdiff_deleted() {
        let original = "line1\ndeleted line\nline3\n";
        let current = "line1\nline3\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // Deletion marker should be after line 0 (where line1 is)
        assert!(result.deleted_after.contains_key(&0));
        assert_eq!(result.deleted_after.get(&0), Some(&1)); // 1 line deleted
        assert!(result.statuses.is_empty()); // No modifications or additions
    }

    #[test]
    fn test_compute_line_statuses_from_textdiff_multiple_deletions() {
        let original = "line1\ndeleted1\ndeleted2\ndeleted3\nline5\n";
        let current = "line1\nline5\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // 3 lines deleted after line 0
        assert!(result.deleted_after.contains_key(&0));
        assert_eq!(result.deleted_after.get(&0), Some(&3));
        assert!(result.statuses.is_empty()); // No modifications or additions
    }

    #[test]
    fn test_compute_line_statuses_from_textdiff_mixed_changes() {
        let original = "line1\nold\nline3\n";
        let current = "line1\nnew\nnew2\nline3\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // Line 1 modified (old -> new), line 2 added (new2)
        assert_eq!(result.statuses.get(&1), Some(&LineStatus::Modified));
        assert_eq!(result.statuses.get(&2), Some(&LineStatus::Added));
        assert!(result.deleted_after.is_empty());
        // Modified line mapping: new_idx 1 -> old_idx 1
        assert_eq!(result.modified_mapping.get(&1), Some(&1));
    }

    #[test]
    fn test_modified_line_mapping_preserves_index() {
        // Test that mapping works correctly when lines are modified in place
        let original = "line1\noriginal line 2\nline3\noriginal line 4\n";
        let current = "line1\nmodified line 2\nline3\nmodified line 4\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // Lines 1 and 3 are modified (0-indexed)
        assert_eq!(result.statuses.get(&1), Some(&LineStatus::Modified));
        assert_eq!(result.statuses.get(&3), Some(&LineStatus::Modified));
        // Mapping should preserve indices since no lines added/deleted
        assert_eq!(result.modified_mapping.get(&1), Some(&1));
        assert_eq!(result.modified_mapping.get(&3), Some(&3));
    }

    #[test]
    fn test_compute_inline_diff_insertion() {
        let original = "Hello world";
        let current = "Hello beautiful world";

        let changes = compute_inline_diff(original, current).unwrap();

        // Should be: Unchanged("Hello "), Inserted("beautiful "), Unchanged("world")
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0].change_type, InlineChangeType::Unchanged);
        assert_eq!(changes[0].text, "Hello ");
        assert_eq!(changes[1].change_type, InlineChangeType::Inserted);
        assert_eq!(changes[1].text, "beautiful ");
        assert_eq!(changes[2].change_type, InlineChangeType::Unchanged);
        assert_eq!(changes[2].text, "world");
    }

    #[test]
    fn test_compute_inline_diff_deletion() {
        let original = "Hello beautiful world";
        let current = "Hello world";

        let changes = compute_inline_diff(original, current).unwrap();

        // Should be: Unchanged("Hello "), Deleted("beautiful "), Unchanged("world")
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0].change_type, InlineChangeType::Unchanged);
        assert_eq!(changes[0].text, "Hello ");
        assert_eq!(changes[1].change_type, InlineChangeType::Deleted);
        assert_eq!(changes[1].text, "beautiful ");
        assert_eq!(changes[2].change_type, InlineChangeType::Unchanged);
        assert_eq!(changes[2].text, "world");
    }

    #[test]
    fn test_compute_inline_diff_replacement() {
        let original = "let x = 5";
        let current = "let x = 10";

        let changes = compute_inline_diff(original, current).unwrap();

        // Should have: Unchanged("let x = "), Deleted("5"), Inserted("10")
        assert!(changes.len() >= 3);
        // Find the deleted and inserted parts
        let deleted: Vec<_> = changes
            .iter()
            .filter(|c| c.change_type == InlineChangeType::Deleted)
            .collect();
        let inserted: Vec<_> = changes
            .iter()
            .filter(|c| c.change_type == InlineChangeType::Inserted)
            .collect();

        assert!(!deleted.is_empty());
        assert!(!inserted.is_empty());
    }

    #[test]
    fn test_compute_inline_diff_same_text() {
        let text = "Hello world";

        let changes = compute_inline_diff(text, text).unwrap();

        // Should be single unchanged segment
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].change_type, InlineChangeType::Unchanged);
        assert_eq!(changes[0].text, text);
    }

    #[test]
    fn test_multiple_consecutive_modified_lines() {
        let original = "line1\noriginal A\noriginal B\noriginal C\nline5\n";
        let current = "line1\nmodified A\nmodified B\nmodified C\nline5\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        // All 3 lines should be Modified, not DeletedAfter + Added
        assert_eq!(result.statuses.get(&1), Some(&LineStatus::Modified));
        assert_eq!(result.statuses.get(&2), Some(&LineStatus::Modified));
        assert_eq!(result.statuses.get(&3), Some(&LineStatus::Modified));
        assert!(result.deleted_after.is_empty());
    }

    #[test]
    fn test_more_deletes_than_inserts() {
        // 3 lines replaced by 1 line: 3 Del + 1 Ins → 1 Modified + 2 deleted
        let original = "line1\nold A\nold B\nold C\nline5\n";
        let current = "line1\nnew A\nline5\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        assert_eq!(result.statuses.get(&1), Some(&LineStatus::Modified));
        // 2 unpaired deletions after Modified line (index 1)
        assert_eq!(result.deleted_after.get(&1), Some(&2));
    }

    #[test]
    fn test_more_inserts_than_deletes() {
        // 1 line replaced by 3 lines: 1 Del + 3 Ins → 1 Modified + 2 Added
        let original = "line1\nold A\nline3\n";
        let current = "line1\nnew A\nnew B\nnew C\nline3\n";

        let diff = similar::TextDiff::from_lines(original, current);
        let result = compute_line_statuses_from_textdiff(&diff);

        assert_eq!(result.statuses.get(&1), Some(&LineStatus::Modified));
        assert_eq!(result.statuses.get(&2), Some(&LineStatus::Added));
        assert_eq!(result.statuses.get(&3), Some(&LineStatus::Added));
        assert!(result.deleted_after.is_empty());
    }

    #[test]
    fn test_update_from_buffer_empty_original_marks_all_added() {
        // Simulate a new/untracked file: original_content is empty string
        let mut cache = GitDiffCache {
            original_content: Some(Arc::from("")),
            line_statuses: HashMap::new(),
            deleted_after_lines: HashMap::new(),
            modified_line_mapping: HashMap::new(),
            last_updated: std::time::Instant::now(),
            fallback_original: None,
            original_from_git: true,
            index_content: None,
            unstaged_lines: HashSet::new(),
            unstaged_deletions: HashSet::new(),
            generation: 0,
            inline_diffs: RefCell::default(),
        };

        let result = cache.update_from_buffer("line1\nline2\n");
        assert!(result.is_ok());
        // All lines in an untracked file should show as Added
        assert_eq!(
            cache.line_statuses.get(&0),
            Some(&LineStatus::Added),
            "First line should be Added for untracked file"
        );
        assert_eq!(
            cache.line_statuses.get(&1),
            Some(&LineStatus::Added),
            "Second line should be Added for untracked file"
        );
        assert!(cache.deleted_after_lines.is_empty());
        assert!(cache.modified_line_mapping.is_empty());
    }

    /// A file outside any repository diffs against the fallback, and keeps
    /// it when git is asked again; git's original, once there, comes first.
    #[test]
    fn the_fallback_original_fills_in_only_where_git_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.c");
        std::fs::write(&file, "one\nTWO\nthree\n").unwrap();
        let mut cache = GitDiffCache::new();

        cache.set_fallback_original(Some("one\ntwo\nthree\n".to_string()));
        cache.update_from_buffer("one\nTWO\nthree\n").unwrap();
        assert_eq!(cache.get_line_status(1), LineStatus::Modified);
        assert!(cache.diffs_against_fallback());

        // A reload finds no repository: the fallback stays, to diff again.
        let reload = GitDiffAsyncResult::new(file.clone(), None, None, "one\nTWO\nthree\n");
        assert_eq!(cache.apply_async_result(reload), AsyncApplied::NeedsDiff);
        assert_eq!(cache.get_line_status(1), LineStatus::Modified);

        // Git has the file: its original wins over the fallback.
        cache.apply_async_result(GitDiffAsyncResult::new(
            file,
            Some("one\nTWO\nthree\n".to_string()),
            None,
            "one\nTWO\nthree\n",
        ));
        assert_eq!(cache.get_line_status(1), LineStatus::Unchanged);
        assert!(!cache.diffs_against_fallback());
        cache.set_fallback_original(Some("x\n".to_string()));
        cache.update_from_buffer("one\nTWO\nthree\n").unwrap();
        assert_eq!(cache.get_line_status(1), LineStatus::Unchanged);

        // Taken back while git is silent: no markers.
        let mut outside = GitDiffCache::new();
        outside.set_fallback_original(Some("x\n".to_string()));
        outside.set_fallback_original(None);
        let none = GitDiffAsyncResult::new(dir.path().join("b.c"), None, None, "y\n");
        assert_eq!(outside.apply_async_result(none), AsyncApplied::Markers);
        assert_eq!(outside.get_line_status(0), LineStatus::Unchanged);
    }

    /// A change the index has is staged; one on top of it, or one the index
    /// lacks, is not.
    #[test]
    fn staged_changes_are_told_from_the_rest() {
        let mut cache = GitDiffCache::new();
        cache.set_original_content(Some("a\nb\nc\nd\ne\n".into()));
        cache.set_index_content(Some("a\nB\nc\ne\n".into()));
        cache.update_from_buffer("a\nB\nc\nX\nnew\n").unwrap();
        assert!(cache.is_staged(1));
        assert!(!cache.is_staged(3), "d → X is not in the index");
        assert!(!cache.is_staged(0), "unchanged");
        assert!(cache.has_staged(0..=1));
        assert!(!cache.has_unstaged(0..=1));
        assert!(cache.has_unstaged(3..=4));
        assert_eq!(cache.change_starts(), vec![1, 3]);

        // Nothing is staged where the original is not git's.
        let mut fallback = GitDiffCache::new();
        fallback.set_fallback_original(Some("a\n".into()));
        fallback.update_from_buffer("b\n").unwrap();
        assert!(!fallback.is_staged(0));
        assert!(!fallback.has_unstaged(0..=0));
    }

    /// A diff made on a worker lands; one made against an original replaced
    /// since it started is dropped.
    #[test]
    fn a_worker_diff_against_a_replaced_original_is_dropped() {
        let mut cache = GitDiffCache::new();
        cache.set_original_content(Some("a\nb\n".into()));
        let rx = diff_async(cache.diff_base(), || "a\nB\n".to_string());
        let diff = rx.recv().unwrap();
        assert!(cache.apply_line_diff(diff));
        assert_eq!(cache.get_line_status(1), LineStatus::Modified);

        let stale = cache.diff_base().diff("x\ny\n");
        cache.set_original_content(Some("a\nB\n".into()));
        cache.update_from_buffer("a\nB\n").unwrap();
        assert!(!cache.apply_line_diff(stale));
        assert_eq!(cache.get_line_status(0), LineStatus::Unchanged);
        assert_eq!(cache.get_line_status(1), LineStatus::Unchanged);
    }

    #[test]
    fn the_background_load_diffs_the_text_it_is_given() {
        let temp = termide_test_support::TempRepo::new();
        let repo = temp.path();
        temp.write("f", "a\nb\n");
        temp.commit_all("one");

        let path = repo.join("f");
        let mut cache = GitDiffCache::new();
        // The file on disk is unchanged; the text handed over is not.
        let result = load_original_async(path, || "a\nB\nc\n".to_string())
            .recv()
            .unwrap();
        assert_eq!(cache.apply_async_result(result), AsyncApplied::Markers);
        assert_eq!(cache.get_line_status(0), LineStatus::Unchanged);
        assert_eq!(cache.get_line_status(1), LineStatus::Modified);
        assert_eq!(cache.get_line_status(2), LineStatus::Added);
    }

    #[test]
    fn a_staged_removal_is_told_from_one_that_is_not() {
        let mut cache = GitDiffCache::new();
        cache.set_original_content(Some("a\nb\nc\nd\ne\n".into()));
        cache.set_index_content(Some("a\nc\nd\ne\n".into()));
        cache.update_from_buffer("a\nc\nd\n").unwrap();
        assert!(cache.is_deletion_staged(0));
        assert!(!cache.is_deletion_staged(2));
        assert_eq!(cache.change_starts(), vec![0, 2]);
    }
}
