//! The answers to git prompts: commits, reverts and stashes.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;

impl App {
    /// Act on the answer `value` to `action`, a git prompt.
    pub(super) fn git_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            // Git actions will open panels directly, should not get here
            PendingAction::OpenGitStatus | PendingAction::OpenGitLog => {}
            // Git file action from File Info modal
            PendingAction::GitFileAction {
                file_path,
                repo_path,
                is_staged,
            } => {
                self.handle_git_file_action(value, &file_path, &repo_path, is_staged)?;
            }
            // Git commit action
            PendingAction::GitCommit { repo_path } => {
                self.handle_git_commit(value, &repo_path)?;
            }
            // Git revert file action (with confirmation)
            PendingAction::GitRevertFile {
                file_path,
                repo_path,
                is_staged,
            } => {
                self.handle_git_revert_file(value, &file_path, &repo_path, is_staged)?;
            }
            // Git revert all changes action (with confirmation)
            PendingAction::GitRevertAll { repo_path } => {
                self.handle_git_revert_all(value, &repo_path)?;
            }
            // Git stash push: create new stash with user message
            PendingAction::GitStashPush { repo_path } => {
                self.handle_git_stash_push(repo_path, value)?;
            }
            // Git stash drop: drop stash after confirmation
            PendingAction::GitStashDrop { repo_path, index } => {
                self.handle_git_stash_drop(repo_path, index, value)?;
            }
            // Git stash rename: change message
            PendingAction::GitStashRename { repo_path, index } => {
                if let Some(new_message) = value.get::<String>() {
                    let new_message = new_message.trim();
                    if !new_message.is_empty() {
                        let new_message = new_message.to_string();
                        self.spawn_git_command(
                            &repo_path,
                            crate::state::GitJobKind::StashRename,
                            move |repo| termide_git::stash_rename(repo, index, &new_message),
                        );
                    }
                }
            }
            // Git stash action: user chose from context menu (Pop/Apply/Drop/Diff)
            PendingAction::GitStashAction {
                repo_path,
                index,
                ref_str,
            } => {
                self.handle_git_stash_action(repo_path, index, ref_str, value)?;
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
