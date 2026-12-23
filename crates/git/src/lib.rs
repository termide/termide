//! Git integration for termide.
//!
//! Provides git status, diff information, and repository utilities.

use std::process::Command;
use std::sync::OnceLock;

// Internal modules
mod blame;
mod branches;
pub(crate) mod command;
mod commits;
mod discovery;
mod files;
pub mod graph;
mod lines;
mod log_stream;
mod operations;
mod patch;
mod remote_url;
mod repo_manager;
mod repo_tree;
mod review;
mod stash;
mod status;

// Public submodules
pub mod diff;

// Re-export from internal modules
pub use blame::{get_blame_async, BlameEntry};
pub use branches::{
    branch_label, checkout_branch, get_ahead_behind, get_ahead_behind_of, get_all_branches,
    get_branch_list, get_branches, get_current_branch, linked_worktrees, BranchInfo,
};
pub use command::{network_command, SshAuth};
pub use commits::{
    get_commit_details, get_commit_diff, get_file_diff, get_file_diff_stats, CommitDetails,
    CommitInfo, DiffStats,
};
pub use discovery::{
    find_all_repos, find_repo_root, find_repos_from_paths, find_toplevel_repo, find_toplevel_repos,
    get_repo_name, repo_paths_overlap, without_ancestor_repos,
};
pub use files::{get_line_stats, get_staged_files, get_unstaged_files, StagedFile, UnstagedFile};
pub use lines::{
    index_file_content, index_version, revert_lines, stage_lines, unstage_lines, LineRevert,
};
pub use log_stream::{LogChunk, LogSearch, LogStream};
pub use operations::{
    commit, init_repo, revert_all, revert_file, revert_staged_file, stage_all, stage_file,
    stage_files, unstage_all, unstage_file, unstage_files,
};
pub use patch::{apply_part, restore_blob, save_blob, PatchAction, PatchError, PatchPart};
pub use remote_url::{get_commit_web_url, remote_host};
pub use repo_manager::{project_repos, RepoManager};
pub use repo_tree::{
    flat_rows, relative_name, repo_tree, repo_tree_indexed, tree_prefixes, RepoFolds, RepoRow,
};
pub use review::{Rejected, Review, ReviewDiff};
pub use stash::{
    stash_apply, stash_diff, stash_drop, stash_info, stash_list, stash_pop, stash_push,
    stash_rename, StashEntry, StashInfo,
};
pub use status::{
    get_git_status, get_git_status_async, get_repo_status, GitRepoStatus, GitStatus,
    GitStatusAsyncResult, GitStatusCache,
};

// Re-export diff types
pub use diff::{
    compute_inline_diff, diff_async, load_original_async, AsyncApplied, DiffBase,
    GitDiffAsyncResult, GitDiffCache, InlineChange, InlineChangeType, LineDiff, LineStatus,
};

/// Global flag for git availability on system.
static GIT_AVAILABLE: OnceLock<bool> = OnceLock::new();

/// Check if git is available on system.
pub fn is_available() -> bool {
    *GIT_AVAILABLE.get_or_init(|| {
        Command::new("git")
            .arg("--version")
            .env("PATH", termide_fsutil::absolute_path_var())
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    })
}
