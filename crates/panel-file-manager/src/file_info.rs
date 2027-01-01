use std::fs;
use std::sync::mpsc;

use super::{utils, FileManager};
use termide_core::{SegmentKind, StatusSegment};
use termide_modal::{ActionButton, ActiveModal};
use termide_state::{DirSizeResult, PendingAction};
use termide_ui::system_monitor::DiskSpaceInfo;

/// What the git line of a file info modal shows until the worker answers.
pub const GIT_INFO_PLACEHOLDER: &str = "…";

/// What the status bar shows of a file before the file system answers.
const INFO_PLACEHOLDER: &str = "…";

/// The git lines of a file info modal, read on a worker once it is open:
/// they replace its placeholder line.
pub struct FileGitInfo {
    /// The lines in place of the placeholder; none outside a repository.
    pub rows: Vec<(String, String)>,
    /// For changes to act on: the buttons, the one selected, and the action
    /// that answers them.
    pub actions: Option<(Vec<ActionButton>, usize, PendingAction)>,
}

/// Read the git status of `item`, shown from a panel in `current`, for its
/// file info modal.
fn read_git_info(item: &std::path::Path, current: &std::path::Path, is_dir: bool) -> FileGitInfo {
    let t = termide_i18n::t();
    // A directory that is itself a repository root shows its own status.
    let (status, repo) = if is_dir && item.join(".git").exists() {
        (
            termide_git::get_repo_status(item, item),
            Some(item.to_path_buf()),
        )
    } else {
        (
            termide_git::get_repo_status(current, item),
            termide_git::find_repo_root(current),
        )
    };
    let Some(status) = status else {
        return FileGitInfo {
            rows: Vec::new(),
            actions: None,
        };
    };
    let rows = if status.is_ignored {
        vec![(
            t.file_info_git().to_string(),
            t.file_info_git_ignored().to_string(),
        )]
    } else {
        // Three lines: uncommitted, ahead, behind; the empty keys line up
        // with the first line's value.
        vec![
            (
                t.file_info_git().to_string(),
                t.file_info_git_uncommitted(status.uncommitted_changes),
            ),
            (String::new(), t.file_info_git_ahead(status.ahead)),
            (String::new(), t.file_info_git_behind(status.behind)),
        ]
    };
    let has_actions = !status.is_ignored
        && (status.uncommitted_changes > 0 || status.ahead > 0 || status.behind > 0);
    let actions = repo.filter(|_| has_actions).map(|repo_path| {
        let buttons = FileManager::build_git_action_buttons(&status, is_dir);
        let selected = buttons.len().saturating_sub(1); // [Close]
        let action = PendingAction::GitFileAction {
            file_path: item.to_path_buf(),
            repo_path,
            is_staged: false, // File manager shows unstaged files
        };
        (buttons, selected, action)
    });
    FileGitInfo { rows, actions }
}

/// File information for display
#[derive(Clone, Debug)]
pub struct FileInfo {
    pub name: String,
    pub file_type: String,
    pub size: String,
    pub owner: String,
    pub group: String,
    pub mode: String, // Access permissions in format "0755"
    pub symlink_target: Option<String>,
    /// Whether the effective target is a directory (follows symlinks)
    pub target_is_dir: bool,
}

/// What the status bar reads of a local file from the file system.
#[derive(Clone, Debug)]
pub(crate) struct LocalInfo {
    file_type: &'static str,
    symlink_target: Option<String>,
    /// Whether the effective target is a directory (follows symlinks)
    target_is_dir: bool,
    /// A file's size in bytes; `None` for a directory.
    file_size: Option<u64>,
    /// How many items a directory holds, not counting those further down.
    item_count: usize,
    owner: String,
    group: String,
    mode: String,
}

/// The status bar's reading of one local path.
pub(crate) struct LocalInfoMemo {
    pub(crate) path: std::path::PathBuf,
    pub(crate) read: LocalRead,
}

pub(crate) enum LocalRead {
    /// A worker is at it.
    Pending {
        answer: mpsc::Receiver<Option<LocalInfo>>,
        /// The listing was read again meanwhile: the answer may be older than
        /// it. Kept rather than started over, so that a mount that does not
        /// answer holds one worker and not one for each reload.
        outdated: bool,
    },
    /// `None` when the path could not be read.
    Done(Option<LocalInfo>),
}

/// How long drawing the status bar waits for a read just started. A disk that
/// answers does so well within it, and the bar does not flicker as the cursor
/// moves; one that hangs costs no more than this.
const LOCAL_READ_GRACE: std::time::Duration = std::time::Duration::from_millis(10);

impl LocalInfo {
    /// Read `path`'s entry, following a symlink for size, owner and mode;
    /// `None` when it cannot be read.
    fn read(path: &std::path::Path) -> Option<Self> {
        let symlink_metadata = fs::symlink_metadata(path).ok()?;

        let file_type = if symlink_metadata.is_dir() {
            "Directory"
        } else if symlink_metadata.is_symlink() {
            "Symlink"
        } else {
            "File"
        };

        let symlink_target = if symlink_metadata.is_symlink() {
            fs::read_link(path)
                .ok()
                .map(|p| termide_core::util::shorten_home_path(&p.display().to_string()))
        } else {
            None
        };

        // For size/owner/group/mode, follow the symlink
        let metadata = fs::metadata(path).unwrap_or(symlink_metadata);
        let target_is_dir = metadata.is_dir();
        let file_size = (!target_is_dir).then_some(metadata.len());
        let item_count = if target_is_dir {
            fs::read_dir(path).map_or(0, Iterator::count)
        } else {
            0
        };

        #[cfg(unix)]
        let (owner, group, mode) = {
            use std::os::unix::fs::MetadataExt;
            (
                utils::get_user_name(metadata.uid()),
                utils::get_group_name(metadata.gid()),
                format!("{:04o}", metadata.mode() & 0o7777),
            )
        };

        #[cfg(not(unix))]
        let (owner, group, mode) = {
            let owner = std::env::var("USERNAME").unwrap_or_else(|_| "owner".to_string());
            let mode = if metadata.permissions().readonly() {
                "0444".to_string()
            } else {
                "0644".to_string()
            };
            (owner, String::new(), mode)
        };

        Some(Self {
            file_type,
            symlink_target,
            target_is_dir,
            file_size,
            item_count,
            owner,
            group,
            mode,
        })
    }
}

impl FileManager {
    /// What the status bar shows of the local `path`, read once while the
    /// cursor stays on it and the listing is not read again. The outer `None`
    /// is a read still going on.
    ///
    /// A read of another path is dropped with its receiver, so a late answer
    /// is never shown for the file the cursor has moved to.
    fn local_info(&self, path: &std::path::Path) -> Option<Option<LocalInfo>> {
        let mut memo = self.local_info_memo.borrow_mut();
        if memo.as_ref().is_none_or(|memo| memo.path != path) {
            let (tx, answer) = mpsc::channel();
            let read_path = path.to_path_buf();
            std::thread::spawn(move || {
                let _ = tx.send(LocalInfo::read(&read_path));
            });
            let read = match answer.recv_timeout(LOCAL_READ_GRACE) {
                Ok(info) => LocalRead::Done(info),
                Err(_) => LocalRead::Pending {
                    answer,
                    outdated: false,
                },
            };
            *memo = Some(LocalInfoMemo {
                path: path.to_path_buf(),
                read,
            });
        }
        match &memo.as_ref()?.read {
            LocalRead::Done(info) => Some(info.clone()),
            LocalRead::Pending { .. } => None,
        }
    }

    /// Take the answer of the status bar's read, if it has come. Returns
    /// whether the bar has something new to show.
    pub(crate) fn poll_local_info(&self) -> bool {
        let mut slot = self.local_info_memo.borrow_mut();
        let Some(memo) = slot.as_mut() else {
            return false;
        };
        let LocalRead::Pending { answer, outdated } = &memo.read else {
            return false;
        };
        let info = match answer.try_recv() {
            Ok(info) => info,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        if *outdated {
            // Read again by the next frame.
            *slot = None;
        } else {
            memo.read = LocalRead::Done(info);
        }
        true
    }

    /// Whether the file system has yet to answer the status bar about `path`.
    fn is_reading(&self, path: &std::path::Path) -> bool {
        self.local_info_memo
            .borrow()
            .as_ref()
            .is_some_and(|memo| memo.path == path && matches!(memo.read, LocalRead::Pending { .. }))
    }

    /// Forget what the status bar read of files, for a listing read again.
    pub(crate) fn forget_file_info_memo(&self) {
        let mut slot = self.local_info_memo.borrow_mut();
        match slot.as_mut().map(|memo| &mut memo.read) {
            Some(LocalRead::Pending { outdated, .. }) => *outdated = true,
            _ => *slot = None,
        }
    }

    /// Get information about the currently selected file
    pub fn get_current_file_info(&self) -> Option<FileInfo> {
        let te = self.entry_under_cursor()?;
        let entry = &te.file_entry;

        // Handle ".." directory for remote paths
        if entry.name == ".." && self.is_remote() {
            return Some(FileInfo {
                name: "..".to_string(),
                file_type: "Directory".to_string(),
                size: "DIR".to_string(),
                owner: "remote".to_string(),
                group: "remote".to_string(),
                mode: "????".to_string(),
                symlink_target: None,
                target_is_dir: true,
            });
        }

        // For remote files, use FileEntry metadata directly (from VfsEntry)
        if self.is_remote() {
            let file_type = if entry.is_dir {
                "Directory"
            } else if entry.is_symlink {
                "Symlink"
            } else {
                "File"
            };

            let size = if entry.is_dir {
                "DIR".to_string()
            } else {
                entry
                    .size
                    .map(utils::format_size)
                    .unwrap_or_else(|| "Unknown".to_string())
            };

            let mode = if entry.is_executable {
                "0755".to_string()
            } else if entry.is_readonly {
                "0444".to_string()
            } else {
                "0644".to_string()
            };

            return Some(FileInfo {
                name: entry.name.clone(),
                file_type: file_type.to_string(),
                size,
                owner: "remote".to_string(),
                group: "remote".to_string(),
                mode,
                symlink_target: None,
                target_is_dir: entry.is_dir,
            });
        }

        // Local file handling — use full_path so nested tree entries resolve correctly
        let file_path = if entry.name == ".." {
            self.current_path
                .parent()
                .unwrap_or(&self.current_path)
                .to_path_buf()
        } else {
            te.full_path.clone()
        };

        let Some(info) = self.local_info(&file_path) else {
            // What the listing knows, until the file system answers.
            let unknown = || INFO_PLACEHOLDER.to_string();
            let file_type = if entry.is_symlink {
                "Symlink"
            } else if entry.is_dir {
                "Directory"
            } else {
                "File"
            };
            return Some(FileInfo {
                name: entry.name.clone(),
                file_type: file_type.to_string(),
                size: entry
                    .size
                    .filter(|_| !entry.is_dir)
                    .map_or_else(unknown, utils::format_size),
                owner: unknown(),
                group: unknown(),
                mode: unknown(),
                symlink_target: None,
                target_is_dir: entry.is_dir,
            });
        };
        let LocalInfo {
            file_type,
            symlink_target,
            target_is_dir,
            file_size,
            item_count,
            owner,
            group,
            mode,
        } = info?;

        let name = entry.name.clone();

        // Size string. Files: the plain byte size. Directories: the recursive
        // size (from the shared cache the size-scheduler / a prior info-modal
        // populates; `…` until known) plus the immediate, non-recursive child
        // count in parentheses — matching the info modal, e.g. "3.0 KB (5 items)".
        let size = if target_is_dir {
            let t = termide_i18n::t();
            let size_part = match utils::shared_dir_size_cache().get(&file_path) {
                Some(o) if o.overflowed => format!("{}+", utils::format_size(o.size)),
                Some(o) => utils::format_size(o.size),
                None => INFO_PLACEHOLDER.to_string(),
            };
            format!("{} ({})", size_part, t.file_info_items(item_count))
        } else {
            file_size.map(utils::format_size).unwrap_or_default()
        };

        Some(FileInfo {
            name,
            file_type: file_type.to_string(),
            size,
            owner,
            group,
            mode,
            symlink_target,
            target_is_dir,
        })
    }

    /// The status bar for the file under the cursor:
    /// ` Dir:/File: name [→ target] | Mod: 0755 | Owner: user:group | Size: … [| Selected: N]`.
    /// Empty when there is no such file, leaving the bar to status messages.
    pub(crate) fn status_bar_segments(&self) -> Vec<StatusSegment> {
        let Some(info) = self.get_current_file_info() else {
            return Vec::new();
        };
        file_info_segments(info, self.get_selected_count())
    }

    /// Show file/directory information (Space)
    pub(crate) fn show_file_info(&mut self) {
        use std::time::SystemTime;

        // Clone the data we need to avoid borrow issues with self
        let te = match self.entry_under_cursor() {
            Some(te) => te.clone(),
            None => return,
        };
        let entry = &te.file_entry;

        // Handle remote file info display
        if self.is_remote() {
            let t = termide_i18n::t();

            // Determine type and title
            let (modal_title, is_dir) = if entry.is_dir {
                (t.file_info_title_directory(&entry.name), true)
            } else if entry.is_symlink {
                (t.file_info_title_symlink(&entry.name), false)
            } else {
                (t.file_info_title_file(&entry.name), false)
            };

            let size = if is_dir {
                "DIR".to_string()
            } else {
                entry
                    .size
                    .map(utils::format_size)
                    .unwrap_or_else(|| "Unknown".to_string())
            };

            let modified = entry
                .modified
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| {
                    chrono::DateTime::from_timestamp(d.as_secs() as i64, 0)
                        .map(|dt| {
                            dt.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_else(|| "Unknown".to_string())
                })
                .unwrap_or_else(|| "Unknown".to_string());

            let mode = if entry.is_executable {
                "0755"
            } else if entry.is_readonly {
                "0444"
            } else {
                "0644"
            };

            // Collect data for remote file (no git status)
            let data = vec![
                (t.file_info_path().to_string(), self.display_path()),
                (t.file_info_size().to_string(), size),
                (t.file_info_owner().to_string(), "remote".to_string()),
                (t.file_info_group().to_string(), "remote".to_string()),
                (t.file_info_modified().to_string(), modified),
                ("Mode".to_string(), mode.to_string()),
            ];

            let modal = termide_modal::InfoModal::new(modal_title, data);
            self.modal_request = Some((
                PendingAction::ClosePanel,
                ActiveModal::Info(Box::new(modal)),
            ));

            return;
        }

        // Local file handling
        let file_path = te.full_path.clone();

        // A file system that has not answered the status bar would hold the
        // window, and the program with it: show what is known.
        if self.is_reading(&file_path) {
            let t = termide_i18n::t();
            let title = if entry.is_symlink {
                t.file_info_title_symlink(&entry.name)
            } else if entry.is_dir {
                t.file_info_title_directory(&entry.name)
            } else {
                t.file_info_title_file(&entry.name)
            };
            let data = vec![
                (
                    t.file_info_path().to_string(),
                    termide_core::util::shorten_home_path(&file_path.display().to_string()),
                ),
                (t.file_info_size().to_string(), INFO_PLACEHOLDER.to_string()),
            ];
            self.modal_request = Some((
                PendingAction::ClosePanel,
                ActiveModal::Info(Box::new(termide_modal::InfoModal::new(title, data))),
            ));
            return;
        }

        // Use symlink_metadata to detect symlinks before following them
        let symlink_meta = fs::symlink_metadata(&file_path).ok();
        let is_symlink = symlink_meta
            .as_ref()
            .map(|m| m.is_symlink())
            .unwrap_or(false);

        if let Ok(metadata) = fs::metadata(&file_path) {
            let t = termide_i18n::t();

            // Determine type and title (use symlink_metadata for type detection)
            let (modal_title, is_dir) = if is_symlink {
                (t.file_info_title_symlink(&entry.name), metadata.is_dir())
            } else if metadata.is_dir() {
                (t.file_info_title_directory(&entry.name), true)
            } else {
                (t.file_info_title_file(&entry.name), false)
            };

            // Immediate (non-recursive) child count, shown in parentheses on
            // the size line. Cheap read_dir; the recursive byte total is
            // computed asynchronously below and patched in later.
            let dir_item_count = if is_dir {
                fs::read_dir(&file_path).map(|rd| rd.count()).ok()
            } else {
                None
            };

            let size = if is_dir {
                match dir_item_count {
                    Some(n) => {
                        format!(
                            "{}... ({})",
                            t.file_info_calculating(),
                            t.file_info_items(n)
                        )
                    }
                    None => format!("{}...", t.file_info_calculating()),
                }
            } else {
                utils::format_size(metadata.len())
            };

            #[cfg(unix)]
            let (owner, group, file_mode, perm_access) = {
                use std::os::unix::fs::MetadataExt;
                use termide_modal::PermAccess;
                // SAFETY: geteuid(2) takes nothing and cannot fail.
                let euid = unsafe { libc::geteuid() };
                let file_uid = metadata.uid();
                let access = if euid == 0 {
                    PermAccess::Root
                } else if euid == file_uid {
                    PermAccess::Owner
                } else {
                    PermAccess::ReadOnly
                };
                (
                    utils::get_user_name(file_uid),
                    utils::get_group_name(metadata.gid()),
                    Some(metadata.mode()),
                    access,
                )
            };

            #[cfg(not(unix))]
            let (owner, group, file_mode, perm_access) = {
                let owner = std::env::var("USERNAME").unwrap_or_else(|_| "owner".to_string());
                (
                    owner,
                    String::new(),
                    None::<u32>,
                    termide_modal::PermAccess::ReadOnly,
                )
            };

            let modified = metadata
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| {
                    chrono::DateTime::from_timestamp(d.as_secs() as i64, 0)
                        .map(|dt| {
                            dt.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_else(|| "Unknown".to_string())
                })
                .unwrap_or_else(|| "Unknown".to_string());

            let created = metadata
                .created()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| {
                    chrono::DateTime::from_timestamp(d.as_secs() as i64, 0)
                        .map(|dt| {
                            dt.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_else(|| "Unknown".to_string())
                })
                .unwrap_or_else(|| "Unknown".to_string());

            // Collect data without Name and Type
            let mut data = vec![(
                t.file_info_path().to_string(),
                termide_core::util::shorten_home_path(&file_path.display().to_string()),
            )];

            if is_symlink {
                if let Ok(target) = fs::read_link(&file_path) {
                    data.push((
                        t.file_info_target().to_string(),
                        termide_core::util::shorten_home_path(&target.display().to_string()),
                    ));
                }
            }

            data.extend([
                (t.file_info_size().to_string(), size),
                (t.file_info_owner().to_string(), owner),
                (t.file_info_group().to_string(), group),
                (t.file_info_created().to_string(), created),
                (t.file_info_modified().to_string(), modified),
            ]);

            // The git lines come from `git status --ignored`, which in a large
            // tree takes a while: the modal opens with a placeholder, and a
            // worker reads them (see `FileGitInfo`).
            data.push((
                t.file_info_git().to_string(),
                GIT_INFO_PLACEHOLDER.to_string(),
            ));
            {
                let (tx, rx) = mpsc::channel();
                let (item, current) = (file_path.clone(), self.current_path.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(read_git_info(&item, &current, is_dir));
                });
                self.git_info_receiver = Some(rx);
            }

            // Helper: attach permissions widget to modal if available
            let attach_permissions =
                |mut modal: termide_modal::InfoActionModal| -> termide_modal::InfoActionModal {
                    if let Some(mode) = file_mode {
                        modal = modal.with_permissions(mode, perm_access);
                    }
                    modal
                };

            if is_symlink {
                // Symlink — show "Follow symlink" button
                let target_path =
                    dunce::canonicalize(&file_path).unwrap_or_else(|_| file_path.clone());
                let buttons = vec![
                    ActionButton::new(t.file_info_follow_symlink(), "follow"),
                    ActionButton::new(t.git_action_close(), "close"),
                ];
                let modal = attach_permissions(
                    termide_modal::InfoActionModal::new(modal_title, data.clone(), buttons)
                        .with_selected_button(1),
                );
                self.modal_request = Some((
                    PendingAction::FollowSymlink { target_path },
                    ActiveModal::InfoAction(Box::new(modal)),
                ));
            } else {
                // Regular file/dir, with the permissions editor where there
                // are permissions; changes to act on bring git buttons later.
                let buttons = vec![ActionButton::new(t.git_action_close(), "close")];
                let modal = attach_permissions(
                    termide_modal::InfoActionModal::new(modal_title, data.clone(), buttons)
                        .with_selected_button(0),
                );
                self.modal_request = Some((
                    PendingAction::ChangePermissions {
                        file_path: file_path.clone(),
                    },
                    ActiveModal::InfoAction(Box::new(modal)),
                ));
            }

            if is_dir {
                let (tx, rx) = mpsc::channel();
                let cache_path = file_path;

                std::thread::spawn(move || {
                    let size = utils::calculate_dir_size(&cache_path);
                    // The modal triggers an unbounded walk, so the result
                    // is the exact size. Publish it to the shared dir-size
                    // cache so any panel showing this directory in the wide
                    // view picks it up immediately instead of re-running
                    // its own budgeted walk.
                    utils::shared_dir_size_cache().insert(
                        cache_path,
                        utils::DirSizeOutcome {
                            size,
                            overflowed: false,
                        },
                    );
                    let _ = tx.send(DirSizeResult {
                        size,
                        item_count: dir_item_count,
                    });
                });

                self.dir_size_receiver = Some(rx);
            }
        }
    }

    /// Build action buttons for git info modal
    fn build_git_action_buttons(
        _git_status: &termide_git::GitRepoStatus,
        is_dir: bool,
    ) -> Vec<ActionButton> {
        let t = termide_i18n::t();

        let mut buttons = Vec::new();
        if !is_dir {
            buttons.push(ActionButton::new(t.git_action_edit(), "edit"));
        }
        buttons.push(ActionButton::new(t.git_action_close(), "close"));
        buttons
    }

    /// Get disk space information for the current directory.
    pub fn get_disk_space_info(&self) -> Option<DiskSpaceInfo> {
        // Don't show disk info during VFS connection (status bar should show connection status)
        if self.vfs.has_pending_operation() {
            return None;
        }
        termide_system_monitor::get_disk_space_info(&self.current_path)
    }
}

/// [`FileManager::status_bar_segments`] for `info` and `selected` items.
fn file_info_segments(info: FileInfo, selected: usize) -> Vec<StatusSegment> {
    let t = termide_i18n::t();
    let label = |text: String| StatusSegment::new(text, SegmentKind::Label);
    let value = |text: String| StatusSegment::new(text, SegmentKind::Active);
    let field = |name: &str| label(format!("{}{} ", t.ui_hint_separator(), name));

    let is_dir =
        info.file_type == "Directory" || (info.file_type == "Symlink" && info.target_is_dir);
    let kind = if is_dir {
        t.status_dir()
    } else {
        t.status_file()
    };
    let mut segments = vec![label(format!(" {kind} ")), value(info.name)];
    if let Some(target) = info.symlink_target {
        segments.extend([label(" → ".to_string()), value(target)]);
    }
    segments.extend([
        field(t.status_mod()),
        value(info.mode),
        field(t.status_owner()),
        value(format!("{}:{}", info.owner, info.group)),
        // Files: byte size. Directories: "<recursive size> (N items)", as in
        // the info modal.
        field(t.status_size()),
        value(info.size),
    ]);
    if selected > 0 {
        segments.extend([
            field(t.status_selected()),
            StatusSegment::new(selected.to_string(), SegmentKind::Success),
        ]);
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(file_type: &str, symlink_target: Option<&str>) -> FileInfo {
        FileInfo {
            name: "src".into(),
            file_type: file_type.into(),
            size: "4 KB".into(),
            owner: "me".into(),
            group: "staff".into(),
            mode: "0755".into(),
            symlink_target: symlink_target.map(Into::into),
            target_is_dir: true,
        }
    }

    fn line(segments: &[StatusSegment]) -> String {
        segments.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn the_status_bar_lays_out_the_file_fields() {
        let t = termide_i18n::t();
        let sep = t.ui_hint_separator();
        let segments = file_info_segments(info("Directory", None), 0);
        assert_eq!(
            line(&segments),
            format!(
                " {} src{sep}{} 0755{sep}{} me:staff{sep}{} 4 KB",
                t.status_dir(),
                t.status_mod(),
                t.status_owner(),
                t.status_size()
            )
        );
        assert!(segments
            .iter()
            .all(|s| matches!(s.kind, SegmentKind::Label | SegmentKind::Active)));
    }

    #[test]
    fn a_symlink_shows_its_target_and_a_selection_its_count() {
        let segments = file_info_segments(info("Symlink", Some("~/x")), 3);
        assert!(line(&segments).contains("src → ~/x"));
        let last = segments.last().unwrap();
        assert_eq!((last.text.as_str(), last.kind), ("3", SegmentKind::Success));
    }
}
