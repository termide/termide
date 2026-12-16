//! A commit log read on demand from one running `git log`.
//!
//! The panel shows the first screen at once and asks for more as the user
//! scrolls toward the end of what was read. One `git log` process serves the
//! whole view: a reader thread takes as many commits from its output as were
//! asked for and then stops reading, so git blocks on the full pipe until the
//! next request instead of walking history nobody looks at. Unlike paging with
//! `--skip`, history is walked once, and git's own ASCII `--graph` continues
//! across pieces; the box-drawing graph carries its [`GraphLayout`] from one
//! piece to the next. Dropping the stream kills the process.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, ChildStdout, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use crate::command::{git_command_stdout, hardened_git};
use crate::commits::CommitInfo;
use crate::graph::{GraphCommit, GraphLayout};

/// What the reader thread sends back.
#[derive(Debug)]
pub enum LogChunk {
    /// The next rows, in order, holding `commits` commits (a graph's
    /// connector rows come on top); `done` when the history ended with them.
    Rows {
        rows: Vec<CommitInfo>,
        commits: usize,
        done: bool,
    },
    /// How many commits the history holds in all, counted apart so the first
    /// rows need not wait for it.
    Total(usize),
    /// `git log` failed (a branch that is gone, say): git's own words.
    /// The last `Rows`, with `done`, follows it.
    Failed(String),
    /// A search only: commits it found while still reading toward the
    /// `Rows` that ends the request, so a rare match shows before the
    /// request is filled. They count toward that request.
    Found { rows: Vec<CommitInfo> },
    /// A search only: how many commits of the history it has looked at so
    /// far, sent as it goes and before each `Rows`.
    Scanned(usize),
}

/// What a search of the history looks for: commits whose message (subject
/// and body), author (name or e-mail) or hash holds the query, and with
/// `files`, those that change a file whose path holds it.
///
/// The query is matched as typed, or as a regular expression; either way
/// case-insensitively unless `case_sensitive`.
#[derive(Debug, Clone)]
pub struct LogSearch {
    query: String,
    regex: bool,
    case_sensitive: bool,
    files: bool,
    matcher: regex::Regex,
}

impl PartialEq for LogSearch {
    fn eq(&self, other: &Self) -> bool {
        (&self.query, self.regex, self.case_sensitive, self.files)
            == (&other.query, other.regex, other.case_sensitive, other.files)
    }
}

impl Eq for LogSearch {}

impl LogSearch {
    /// The search for `query`; `None` when there is nothing to look for: an
    /// empty query, or a regular expression that does not compile.
    #[must_use]
    pub fn new(query: &str, regex: bool, case_sensitive: bool, files: bool) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let pattern = if regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        let matcher = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!case_sensitive)
            .build()
            .ok()?;
        Some(Self {
            query: query.to_string(),
            regex,
            case_sensitive,
            files,
            matcher,
        })
    }

    /// Whether `fields` of one commit record match: `%h %an %ar %d %s %H %ae
    /// %B`, then the changed paths, one a line, when the record has them.
    fn matches(&self, fields: &[&str]) -> bool {
        let [_, author, _, _, _, hash, email, message, ..] = fields else {
            return false;
        };
        let paths = fields.get(8).filter(|_| self.files);
        [message, author, email, hash]
            .iter()
            .any(|text| self.matcher.is_match(text))
            || paths.is_some_and(|paths| paths.lines().any(|path| self.matcher.is_match(path)))
    }
}

/// Starts each commit record of a search's `git log` output.
const RECORD: u8 = 0x1e;
/// Parts the fields of a record.
const FIELD: char = '\x1f';
/// How often a search reports what it found and how far it got.
const SEARCH_REPORT: std::time::Duration = std::time::Duration::from_millis(100);

/// A running `git log` and the thread reading it.
pub struct LogStream {
    requests: Sender<usize>,
    chunks: Receiver<LogChunk>,
    child: Arc<Mutex<Option<Child>>>,
}

impl LogStream {
    /// Start reading the history of `branch` (`None` = HEAD) in `repo`, drawn
    /// with the box-drawing graph when `unicode_graph`, else with git's ASCII
    /// `--graph`. Nothing is read until [`LogStream::request`].
    #[must_use]
    pub fn start(repo: &Path, branch: Option<&str>, unicode_graph: bool) -> Self {
        let format = if unicode_graph {
            // Trailing %p adds the space-separated parent hashes for the
            // layout engine. Fields are parted by FIELD, which a subject's tab
            // cannot fake.
            "--format=%h%x1f%an%x1f%ar%x1f%d%x1f%s%x1f%p"
        } else {
            "--format=%h\t%an\t%ar\t%d\t%s"
        };
        let mut args = vec!["log", format];
        if unicode_graph {
            // The layout needs every child before its parents, which the
            // default date order breaks under clock skew; `--graph` implies
            // this order for the ASCII graph.
            args.push("--topo-order");
        } else {
            args.push("--graph");
        }
        if let Some(branch) = branch {
            args.push(branch);
        }
        // A branch named like a file or folder (`docs`) is a revision, not
        // a path to filter by.
        args.push("--");
        let mut parser = Parser::new(unicode_graph);
        Self::spawn(repo, branch, &args, true, move |reader, wanted, _| {
            parser.read(reader, wanted)
        })
    }

    /// Start searching the history of `branch` (`None` = HEAD) in `repo` for
    /// the commits `search` looks for, newest first and without a graph.
    /// [`LogStream::request`] asks for that many more matches; while they are
    /// looked for, [`LogChunk::Found`] and [`LogChunk::Scanned`] tell how it
    /// goes. The history is not counted: its total is the same as the
    /// unsearched log's.
    #[must_use]
    pub fn search(repo: &Path, branch: Option<&str>, search: &LogSearch) -> Self {
        let mut args = vec![
            // Paths as they are, not quoted and escaped.
            "-c",
            "core.quotePath=false",
            "log",
            "--format=%x1e%h%x1f%an%x1f%ar%x1f%d%x1f%s%x1f%H%x1f%ae%x1f%B%x1f",
        ];
        if search.files {
            // Rename detection would read blobs; the paths need only trees.
            args.extend(["--name-only", "--no-renames"]);
        }
        if let Some(branch) = branch {
            args.push(branch);
        }
        args.push("--");
        let mut searcher = Searcher {
            search: search.clone(),
            scanned: 0,
        };
        Self::spawn(repo, branch, &args, false, move |reader, wanted, sender| {
            searcher.read(reader, wanted, sender)
        })
    }

    /// Run `git log` with `args` and the thread that answers requests with
    /// `read`, which takes `wanted` commits from the output and gives back
    /// the rows, how many commits they hold and whether the output ended.
    /// `count` counts the history of `branch` apart.
    fn spawn<R>(repo: &Path, branch: Option<&str>, args: &[&str], count: bool, mut read: R) -> Self
    where
        R: FnMut(
                &mut BufReader<ChildStdout>,
                usize,
                &Sender<LogChunk>,
            ) -> (Vec<CommitInfo>, usize, bool)
            + Send
            + 'static,
    {
        let (requests, wanted) = mpsc::channel::<usize>();
        let (sender, chunks) = mpsc::channel();
        let child = Arc::new(Mutex::new(None));
        let spawned = hardened_git(repo, args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let (stdout, stderr) = match spawned {
            Ok(mut process) => {
                let stdout = process.stdout.take();
                let stderr = process.stderr.take();
                *child.lock().unwrap_or_else(PoisonError::into_inner) = Some(process);
                (stdout, stderr)
            }
            Err(error) => {
                log::warn!("cannot run git log: {error}");
                (None, None)
            }
        };
        // Read apart so a chatty stderr cannot fill its pipe and stall git.
        let stderr = std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut stderr) = stderr {
                let _ = std::io::Read::read_to_end(&mut stderr, &mut text);
            }
            String::from_utf8_lossy(&text).trim().to_string()
        });

        if count {
            let revision = branch.unwrap_or("HEAD").to_string();
            let count_repo = repo.to_path_buf();
            let count_sender = sender.clone();
            std::thread::spawn(move || {
                let total =
                    git_command_stdout(&count_repo, &["rev-list", "--count", &revision, "--"])
                        .and_then(|out| out.trim().parse().ok());
                if let Some(total) = total {
                    let _ = count_sender.send(LogChunk::Total(total));
                }
            });
        }

        let reaper = Arc::clone(&child);
        let head_repo = (branch.is_none()).then(|| repo.to_path_buf());
        std::thread::spawn(move || {
            let mut reader = stdout.map(BufReader::new);
            // A request ends when the stream is dropped: the sender goes away.
            while let Ok(wanted) = wanted.recv() {
                let (rows, commits, done) = match reader.as_mut() {
                    Some(reader) => read(reader, wanted, &sender),
                    None => (Vec::new(), 0, true),
                };
                if done {
                    if let Some(error) = failure(&reaper, stderr, head_repo.as_deref()) {
                        let _ = sender.send(LogChunk::Failed(error));
                    }
                    let _ = sender.send(LogChunk::Rows {
                        rows,
                        commits,
                        done,
                    });
                    break;
                }
                if sender
                    .send(LogChunk::Rows {
                        rows,
                        commits,
                        done,
                    })
                    .is_err()
                {
                    break;
                }
            }
            kill(&reaper);
        });

        Self {
            requests,
            chunks,
            child,
        }
    }

    /// Ask for the next `commits` commits; they arrive as one
    /// [`LogChunk::Rows`]. Asking again before it came queues another piece.
    pub fn request(&self, commits: usize) {
        let _ = self.requests.send(commits.max(1));
    }

    /// What the reader sent since the last call, without waiting.
    #[must_use]
    pub fn try_recv(&self) -> Option<LogChunk> {
        self.chunks.try_recv().ok()
    }
}

impl Drop for LogStream {
    fn drop(&mut self) {
        // The reader may be blocked on a slow git; killing the process ends
        // its read with EOF, and the closed request channel ends its loop.
        kill(&self.child);
    }
}

/// Why `git log`, whose output just ended, failed; `None` when it did not,
/// when the stream killed it, or when the HEAD of `head_repo` (the log of
/// HEAD) has no commit yet, which is an empty history rather than an error.
fn failure(
    child: &Mutex<Option<Child>>,
    stderr: std::thread::JoinHandle<String>,
    head_repo: Option<&Path>,
) -> Option<String> {
    let mut process = child
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()?;
    let status = process.wait().ok()?;
    let stderr = stderr.join().unwrap_or_default();
    if status.success() {
        return None;
    }
    if let Some(repo) = head_repo {
        // No commit on HEAD yet: nothing to show, nothing went wrong.
        git_command_stdout(repo, &["rev-parse", "--verify", "-q", "HEAD"])?;
    }
    Some(match stderr.lines().next() {
        Some(line) => line.to_string(),
        None => format!("git log: {status}"),
    })
}

fn kill(child: &Mutex<Option<Child>>) {
    if let Some(mut process) = child.lock().unwrap_or_else(PoisonError::into_inner).take() {
        let _ = process.kill();
        let _ = process.wait();
    }
}

/// Turns `git log` lines into rows, keeping the graph's layout across calls.
struct Parser {
    unicode_graph: bool,
    layout: GraphLayout,
}

impl Parser {
    fn new(unicode_graph: bool) -> Self {
        Self {
            unicode_graph,
            layout: GraphLayout::default(),
        }
    }

    /// Read lines until `wanted` commits are in, or the output ends; the rows
    /// read, how many commits they hold, and whether the output ended.
    fn read(&mut self, reader: &mut impl BufRead, wanted: usize) -> (Vec<CommitInfo>, usize, bool) {
        let mut rows = Vec::new();
        let mut commits = 0;
        let mut line = Vec::new();
        while commits < wanted {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return (rows, commits, true),
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\n', '\r']);
            commits += if self.unicode_graph {
                self.push_unicode(text, &mut rows)
            } else {
                push_ascii(text, &mut rows)
            };
        }
        (rows, commits, false)
    }

    /// Lay out one `%h %an %ar %d %s %p` line; how many commits it added.
    fn push_unicode(&mut self, line: &str, rows: &mut Vec<CommitInfo>) -> usize {
        // The parents (hex and spaces) come off the end, so whatever the
        // subject holds stays in it.
        let Some((fields, parents)) = line.rsplit_once(FIELD) else {
            return 0;
        };
        let parts: Vec<&str> = fields.splitn(5, FIELD).collect();
        if parts.len() != 5 {
            return 0;
        }
        let commit = commit_info(&parts, None);
        let graph_commit = GraphCommit {
            hash: parts[0].to_string(),
            parents: parents.split_whitespace().map(str::to_string).collect(),
        };
        let mut laid = Vec::new();
        self.layout.push(&graph_commit, 0, &mut laid);
        for row in laid {
            rows.push(match row.commit {
                Some(_) => CommitInfo {
                    graph: Some(row.graph),
                    ..commit.clone()
                },
                None => connector(row.graph),
            });
        }
        1
    }
}

/// Reads a search's commit records and keeps those that match.
struct Searcher {
    search: LogSearch,
    /// Commits looked at so far, over every request.
    scanned: usize,
}

impl Searcher {
    /// Read records until `wanted` of them matched, or the output ends,
    /// sending what was found and how far it got every [`SEARCH_REPORT`];
    /// the matches not sent yet, how many matched in all, and whether the
    /// output ended.
    fn read(
        &mut self,
        reader: &mut impl BufRead,
        wanted: usize,
        sender: &Sender<LogChunk>,
    ) -> (Vec<CommitInfo>, usize, bool) {
        let mut rows = Vec::new();
        let mut matched = 0;
        let mut record = Vec::new();
        let mut reported = std::time::Instant::now();
        let done = loop {
            if matched >= wanted {
                break false;
            }
            // A record ends where the next one starts, or with the output.
            record.clear();
            match reader.read_until(RECORD, &mut record) {
                Ok(0) | Err(_) => break true,
                Ok(_) => {}
            }
            if record.last() == Some(&RECORD) {
                record.pop();
            }
            // The output starts with a separator: an empty record before it.
            if record.is_empty() {
                continue;
            }
            self.scanned += 1;
            let text = String::from_utf8_lossy(&record);
            let fields: Vec<&str> = text.splitn(9, FIELD).collect();
            if self.search.matches(&fields) {
                rows.push(commit_info(&fields, None));
                matched += 1;
            }
            if reported.elapsed() >= SEARCH_REPORT {
                reported = std::time::Instant::now();
                let _ = sender.send(LogChunk::Scanned(self.scanned));
                if !rows.is_empty() {
                    let _ = sender.send(LogChunk::Found {
                        rows: std::mem::take(&mut rows),
                    });
                }
            }
        };
        let _ = sender.send(LogChunk::Scanned(self.scanned));
        (rows, matched, done)
    }
}

/// Parse one line of `git log --graph` in ASCII; how many commits it added.
/// A line with no commit on it is a graph-only row (a merge's diagonals).
fn push_ascii(line: &str, rows: &mut Vec<CommitInfo>) -> usize {
    // Graph lines start with *, |, /, \ or space; the commit info starts at
    // the first hex digit, the hash.
    let graph_end = line.find(|c: char| c.is_ascii_hexdigit()).unwrap_or(0);
    let graph = (graph_end > 0).then(|| line[..graph_end].to_string());
    let info = &line[graph_end..];
    let parts: Vec<&str> = info.splitn(5, '\t').collect();
    if parts.len() == 5 {
        rows.push(commit_info(&parts, graph));
        1
    } else {
        if !info.trim().is_empty() || graph.is_some() {
            rows.push(connector(graph.unwrap_or_else(|| info.to_string())));
        }
        0
    }
}

/// A commit from the `%h %an %ar %d %s` fields of a line.
fn commit_info(parts: &[&str], graph: Option<String>) -> CommitInfo {
    let refs = parts[3].trim();
    CommitInfo {
        hash: parts[0].to_string(),
        author: parts[1].to_string(),
        date: parts[2].to_string(),
        message: parts[4].to_string(),
        graph,
        refs: (!refs.is_empty()).then(|| refs.to_string()),
    }
}

/// A row carrying only a piece of graph.
fn connector(graph: String) -> CommitInfo {
    CommitInfo {
        hash: String::new(),
        author: String::new(),
        date: String::new(),
        message: String::new(),
        graph: Some(graph),
        refs: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use termide_test_support::{git, wait_for};

    /// A repository with `n` commits on `main`, a side branch merged back in
    /// the middle so the graph has connector rows.
    fn repo(n: usize) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        git(path, &["init", "-q", "-b", "main"]);
        for i in 0..n {
            git(
                path,
                &["commit", "-q", "--allow-empty", "-m", &format!("c{i}")],
            );
            if i == n / 2 {
                git(path, &["checkout", "-q", "-b", "side"]);
                git(path, &["commit", "-q", "--allow-empty", "-m", "side"]);
                git(path, &["checkout", "-q", "main"]);
                git(path, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
            }
        }
        dir
    }

    fn next(stream: &LogStream) -> LogChunk {
        wait_for(Duration::from_secs(10), "a chunk arrives", || {
            stream.try_recv()
        })
    }

    fn next_rows(stream: &LogStream) -> (Vec<CommitInfo>, usize, bool) {
        loop {
            if let LogChunk::Rows {
                rows,
                commits,
                done,
            } = next(stream)
            {
                return (rows, commits, done);
            }
        }
    }

    fn graphs(rows: &[CommitInfo]) -> Vec<String> {
        rows.iter()
            .map(|row| format!("{} {}", row.graph.as_deref().unwrap_or(""), row.message))
            .collect()
    }

    #[test]
    fn pieces_join_into_the_history_read_at_once() {
        let dir = repo(12);
        for unicode in [true, false] {
            let whole = LogStream::start(dir.path(), None, unicode);
            whole.request(1000);
            let (all, total, done) = next_rows(&whole);
            // Twelve commits, the side branch and its merge.
            assert_eq!(total, 14);
            assert!(done);

            let pieces = LogStream::start(dir.path(), None, unicode);
            let mut joined = Vec::new();
            let mut read = 0;
            loop {
                pieces.request(3);
                let (rows, commits, done) = next_rows(&pieces);
                assert!(commits <= 3);
                read += commits;
                joined.extend(rows);
                if done {
                    break;
                }
            }
            assert_eq!(read, 14);
            assert_eq!(graphs(&joined), graphs(&all), "unicode: {unicode}");
            assert!(
                all.iter().any(|row| row.hash.is_empty()),
                "the merge draws a connector row"
            );
        }
    }

    #[test]
    fn the_total_is_counted_apart() {
        let dir = repo(4);
        let stream = LogStream::start(dir.path(), Some("main"), true);
        let total = loop {
            if let LogChunk::Total(total) = next(&stream) {
                break total;
            }
        };
        assert_eq!(total, 6);
    }

    #[test]
    fn a_tab_in_a_subject_keeps_the_commit_and_its_graph() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        for message in ["first", "fix:\tthe parser"] {
            git(
                dir.path(),
                &["commit", "-q", "--allow-empty", "-m", message],
            );
        }
        for unicode in [true, false] {
            let stream = LogStream::start(dir.path(), None, unicode);
            stream.request(100);
            let (rows, commits, _) = next_rows(&stream);
            assert_eq!(commits, 2, "unicode: {unicode}");
            assert_eq!(rows.len(), 2, "unicode: {unicode}");
            assert_eq!(rows[0].message, "fix:\tthe parser", "unicode: {unicode}");
            if unicode {
                // Its parent is known: one lane, not a root beside another.
                assert_eq!(graphs(&rows), ["● fix:\tthe parser", "● first"]);
            }
        }
    }

    #[test]
    fn a_parent_dated_after_its_child_comes_below_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let commit = |message: &str, date: &str| {
            let out = termide_test_support::git_command(path)
                .args(["commit", "-q", "--allow-empty", "-m", message])
                .env("GIT_COMMITTER_DATE", date)
                .env("GIT_AUTHOR_DATE", date)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        git(path, &["init", "-q", "-b", "main"]);
        // A clock that ran behind: `base` is dated after its child `late`,
        // and date order would show it before `late`, after `side`.
        commit("base", "2020-01-05T00:00:00Z");
        git(path, &["checkout", "-q", "-b", "side"]);
        commit("side", "2020-01-02T00:00:00Z");
        git(path, &["checkout", "-q", "main"]);
        commit("late", "2020-01-01T00:00:00Z");
        let out = termide_test_support::git_command(path)
            .args(["merge", "-q", "--no-ff", "-m", "merge", "side"])
            .env("GIT_COMMITTER_DATE", "2020-01-06T00:00:00Z")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");

        let stream = LogStream::start(path, None, true);
        stream.request(100);
        let (rows, commits, _) = next_rows(&stream);
        assert_eq!(commits, 4);
        let subjects: Vec<&str> = rows
            .iter()
            .filter(|row| !row.hash.is_empty())
            .map(|row| row.message.as_str())
            .collect();
        assert_eq!(subjects.last(), Some(&"base"), "{subjects:?}");
        // One lane runs into `base`: it is not drawn as a second root.
        let base = rows.iter().find(|row| row.message == "base").unwrap();
        assert_eq!(base.graph.as_deref(), Some("●"), "{:?}", graphs(&rows));
    }

    #[test]
    fn a_repository_with_no_history_ends_at_once() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        let stream = LogStream::start(dir.path(), None, true);
        stream.request(10);
        // An empty history, not a failure.
        let chunk = next(&stream);
        assert!(
            matches!(&chunk, LogChunk::Rows { rows, commits: 0, done: true } if rows.is_empty()),
            "{chunk:?}"
        );
    }

    #[test]
    fn a_branch_named_like_a_folder_shows_its_history() {
        let dir = repo(2);
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/a.md"), "a").unwrap();
        git(dir.path(), &["branch", "docs"]);
        for unicode in [true, false] {
            let stream = LogStream::start(dir.path(), Some("docs"), unicode);
            stream.request(100);
            let (mut rows, mut total) = (None, None);
            while rows.is_none() || total.is_none() {
                match next(&stream) {
                    LogChunk::Rows { commits, done, .. } => rows = Some((commits, done)),
                    LogChunk::Total(count) => total = Some(count),
                    LogChunk::Failed(error) => panic!("{error}"),
                    chunk @ (LogChunk::Found { .. } | LogChunk::Scanned(_)) => {
                        panic!("a search chunk from the log: {chunk:?}")
                    }
                }
            }
            assert_eq!(rows, Some((4, true)), "unicode: {unicode}");
            assert_eq!(total, Some(4));
        }
    }

    /// A repository whose `main` holds, newest first:
    /// - "Add the bloom filter" by bob, adding `src/bloom.rs`;
    /// - "Fix parser" by alice, whose body names the Lexer, in `src/parse.rs`;
    /// - "Merge branch 'side'", merging "side work" by carol (`side.txt`);
    /// - "docs: readme" by bob, adding `README.md`.
    fn search_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let commit = |author: &str, file: &str, message: &[&str]| {
            std::fs::create_dir_all(path.join(file).parent().unwrap()).unwrap();
            std::fs::write(path.join(file), message[0]).unwrap();
            git(path, &["add", file]);
            let mut args = vec![
                "-c".to_string(),
                format!("user.name={author}"),
                "commit".to_string(),
                "-q".to_string(),
            ];
            for paragraph in message {
                args.push("-m".into());
                args.push((*paragraph).to_string());
            }
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            git(path, &args);
        };
        git(path, &["init", "-q", "-b", "main"]);
        commit("bob", "README.md", &["docs: readme"]);
        git(path, &["checkout", "-q", "-b", "side"]);
        commit("carol", "side.txt", &["side work"]);
        git(path, &["checkout", "-q", "main"]);
        git(
            path,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                "Merge branch 'side'",
                "side",
            ],
        );
        commit(
            "alice",
            "src/parse.rs",
            &["Fix parser", "The Lexer dropped the last token."],
        );
        commit("bob", "src/bloom.rs", &["Add the bloom filter"]);
        dir
    }

    /// The subjects of the commits a search finds, read all at once.
    fn found(
        dir: &Path,
        query: &str,
        regex: bool,
        case_sensitive: bool,
        files: bool,
    ) -> Vec<String> {
        let search = LogSearch::new(query, regex, case_sensitive, files).expect("a valid query");
        let stream = LogStream::search(dir, None, &search);
        stream.request(1000);
        let mut subjects = Vec::new();
        loop {
            match next(&stream) {
                LogChunk::Rows { rows, done, .. } => {
                    subjects.extend(rows.into_iter().map(|row| row.message));
                    assert!(done);
                    return subjects;
                }
                LogChunk::Found { rows, .. } => {
                    subjects.extend(rows.into_iter().map(|row| row.message))
                }
                LogChunk::Failed(error) => panic!("{error}"),
                LogChunk::Total(_) | LogChunk::Scanned(_) => {}
            }
        }
    }

    #[test]
    fn a_search_finds_commits_by_subject_and_body() {
        let dir = search_repo();
        assert_eq!(
            found(dir.path(), "parser", false, false, false),
            ["Fix parser"]
        );
        // The body counts, the subject alone is not all.
        assert_eq!(
            found(dir.path(), "lexer", false, false, false),
            ["Fix parser"]
        );
        assert_eq!(
            found(dir.path(), "side", false, false, false),
            ["Merge branch 'side'", "side work"]
        );
        assert!(found(dir.path(), "nothing like it", false, false, false).is_empty());
    }

    #[test]
    fn a_search_finds_commits_by_author_and_hash() {
        let dir = search_repo();
        assert_eq!(
            found(dir.path(), "alice", false, false, false),
            ["Fix parser"]
        );
        // The e-mail too: every commit here is t@t.
        assert_eq!(found(dir.path(), "t@t", false, false, false).len(), 5);
        let hash = git(dir.path(), &["rev-parse", "HEAD~1"]);
        // A prefix longer than the abbreviated hash shown still finds it.
        assert_eq!(
            found(dir.path(), &hash[..16], false, false, false),
            ["Fix parser"]
        );
    }

    #[test]
    fn paths_are_searched_only_when_asked() {
        let dir = search_repo();
        assert!(found(dir.path(), "src/parse", false, false, false).is_empty());
        assert_eq!(
            found(dir.path(), "src/parse", false, false, true),
            ["Fix parser"]
        );
        // A path does not lose what the message finds.
        assert_eq!(
            found(dir.path(), "bloom", false, false, true),
            ["Add the bloom filter"]
        );
        assert_eq!(
            found(dir.path(), "side.txt", false, false, true),
            ["side work"]
        );
    }

    #[test]
    fn a_search_minds_case_and_patterns_when_asked() {
        let dir = search_repo();
        assert_eq!(
            found(dir.path(), "Lexer", false, true, false),
            ["Fix parser"]
        );
        assert!(found(dir.path(), "lexer", false, true, false).is_empty());
        // As typed, a pattern's characters are themselves.
        assert!(found(dir.path(), "fix.*parser", false, false, false).is_empty());
        assert_eq!(
            found(dir.path(), "fix.*parser", true, false, false),
            ["Fix parser"]
        );
        // Made in the same second, the two come in either order.
        let mut anchored = found(dir.path(), "^(docs|side)", true, false, false);
        anchored.sort();
        assert_eq!(anchored, ["docs: readme", "side work"]);
        // Nothing to search for: an empty query, a pattern that is not one.
        assert!(LogSearch::new("", false, false, false).is_none());
        assert!(LogSearch::new("(", true, false, false).is_none());
        assert!(LogSearch::new("(", false, false, false).is_some());
    }

    #[test]
    fn a_search_read_in_pieces_finds_what_it_finds_at_once() {
        let dir = repo(12);
        // c0 … c11, the side commit and the merge: every one has a "c" or an "e".
        let search = LogSearch::new("[ce]", true, false, false).unwrap();
        let whole = found(dir.path(), "[ce]", true, false, false);
        assert_eq!(whole.len(), 14);

        let stream = LogStream::search(dir.path(), Some("main"), &search);
        let (mut joined, mut scanned) = (Vec::new(), 0);
        loop {
            stream.request(3);
            let mut piece = 0;
            let done = loop {
                match next(&stream) {
                    LogChunk::Found { rows } => {
                        piece += rows.len();
                        joined.extend(rows.into_iter().map(|row| row.message));
                    }
                    LogChunk::Rows {
                        rows,
                        commits,
                        done,
                    } => {
                        piece += rows.len();
                        assert_eq!(commits, piece, "the request counts its found rows");
                        joined.extend(rows.into_iter().map(|row| row.message));
                        break done;
                    }
                    LogChunk::Scanned(count) => scanned = count,
                    chunk => panic!("{chunk:?}"),
                }
            };
            assert!(piece <= 3);
            if done {
                break;
            }
        }
        assert_eq!(joined, whole);
        assert_eq!(scanned, 14, "it looked at the whole history");
    }

    #[test]
    fn a_failing_log_says_why() {
        let dir = repo(2);
        let stream = LogStream::start(dir.path(), Some("no-such-branch"), true);
        stream.request(10);
        let error = loop {
            match next(&stream) {
                LogChunk::Failed(error) => break error,
                LogChunk::Rows { .. } => panic!("rows came without the failure"),
                LogChunk::Total(_) | LogChunk::Found { .. } | LogChunk::Scanned(_) => {}
            }
        };
        assert!(!error.is_empty());
        let (rows, _, done) = next_rows(&stream);
        assert!(rows.is_empty() && done);
    }
}
