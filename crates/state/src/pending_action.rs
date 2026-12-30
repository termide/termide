//! Pending action types for modal result handling.

use std::path::PathBuf;
use std::sync::Arc;

use termide_vfs::{VfsManager, VfsPath};

use crate::batch::{BatchOperation, SourceLocation};

/// Where closing or deleting a project was started, to return to once it
/// is done or refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectsOrigin {
    /// The project switcher (`Alt+\`).
    Switcher,
    /// The Projects menu, at this row.
    Menu(usize),
    /// The menu bar, at this project button.
    Button(usize),
}

/// An unpack being prepared: the passwords of encrypted archives are asked
/// for one at a time and replacing existing files is confirmed before it
/// starts. `Debug` keeps the passwords out of logs.
#[derive(Debug, Clone)]
pub struct UnpackPlan {
    pub archives: Vec<PathBuf>,
    pub destination: PathBuf,
    pub passwords: termide_file_ops::ArchivePasswords,
    /// How many archives, in order, have been checked for a password.
    pub checked: usize,
    /// Whether unpacking over existing files was confirmed.
    pub confirmed: bool,
}

/// A conflict a running copy/move worker raised: the worker waits for its
/// answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerConflict {
    /// The operation whose worker waits.
    pub operation_id: termide_file_ops::OperationId,
    /// The item being copied or moved.
    pub source: PathBuf,
    /// The taken path the worker asked about; a name the user picks goes
    /// in its directory.
    pub destination: PathBuf,
    /// Items left after this one, which decides whether "… All" is offered.
    pub remaining_items: usize,
}

/// Action pending modal result
#[derive(Debug, Clone)]
pub enum PendingAction {
    /// Create new file in specified directory
    CreateFile { directory: PathBuf },
    /// Open a path typed in a viewer's "go to" prompt, routed by type.
    /// Relative paths resolve against `base_dir`.
    ViewPath { base_dir: PathBuf },
    /// Create new directory in specified directory
    CreateDirectory { directory: PathBuf },
    /// Delete files/directories (one or multiple)
    DeletePath { paths: Vec<PathBuf> },
    /// Move local files/directories to the system trash
    TrashPath { paths: Vec<PathBuf> },
    /// Delete remote files/directories (one or multiple)
    DeleteRemotePath {
        paths: Vec<VfsPath>,
        vfs_manager: Arc<VfsManager>,
    },
    /// Copy files/directories (one or multiple)
    CopyPath {
        sources: Vec<PathBuf>,
        target_directory: Option<PathBuf>,
        create_symlink: bool,
        create_relative_symlink: bool,
        /// Where `sources` live, as the panel asking knew it: by the time
        /// the prompt is answered nothing else tells.
        source_location: SourceLocation,
    },
    /// Pack files/directories into a new archive; the modal answers with
    /// the archive path. `level` follows the modal's compression row.
    PackPaths {
        sources: Vec<PathBuf>,
        level: termide_vfs::archive::pack::CompressionLevel,
    },
    /// Unpack local archives; the modal answers with the destination
    /// directory (the app builds that modal, as for copy).
    UnpackArchives { archives: Vec<PathBuf> },
    /// Unpack into a destination that already holds files, once confirmed.
    ConfirmUnpack { plan: UnpackPlan },
    /// The password of the encrypted archive `plan.archives[plan.checked]`,
    /// which the modal answers with.
    UnpackPassword { plan: UnpackPlan },
    /// Select (`select`) or unselect the active file manager's entries
    /// matching the mask the modal answers with.
    SelectByMask { select: bool },
    /// Open the encrypted archive at `archive` (its root) with the password
    /// the modal answers with.
    ArchivePassword { archive: termide_vfs::VfsPath },
    /// Whether to trust the SSH server key with `fingerprint` that stopped
    /// the connection to `url`. The modal answers with a button id; the
    /// file manager waiting on that key acts on it.
    HostKey { url: String, fingerprint: String },
    /// A password-vault prompt (master password, a login password, a git
    /// user name). The app's vault controller holds what it is for, so no
    /// secret travels in a pending action.
    Vault,
    /// Move files/directories (one or multiple)
    MovePath {
        sources: Vec<PathBuf>,
        target_directory: Option<PathBuf>,
        /// As for [`Self::CopyPath`].
        source_location: SourceLocation,
    },
    /// Save unnamed file (Save As)
    SaveFileAs { directory: PathBuf },
    /// Write in-memory content to a Save-As-chosen path (from a read-only
    /// viewer such as the diagram panel). Relative names resolve against
    /// `directory`.
    SaveContentAs { directory: PathBuf, content: String },
    /// Save the editor as `path`, which already exists, once replacing it
    /// is confirmed.
    ConfirmSaveFileAs { path: PathBuf, executable: bool },
    /// Write `content` to `path`, which already exists, once replacing it
    /// is confirmed.
    ConfirmSaveContentAs { path: PathBuf, content: String },
    /// Close panel (with confirmation if there are unsaved changes)
    ClosePanel,
    /// Close editor with choice: save, don't save, cancel
    CloseEditorWithSave,
    /// Editing turned off over unsaved work in the editor of `path`, text or
    /// hex: save it, discard it, or keep editing.
    StopEditing { path: PathBuf },
    /// A selection a panel raised with `SelectAction::Custom`; the chosen
    /// index is delivered back to the panels as `PanelCommand::SelectionMade`
    /// with this action string.
    PanelSelection { action: String },
    /// A checklist a panel raised with `PanelEvent::ShowChecklist`; the keys
    /// left checked go back as `PanelCommand::ChecklistDone` however it closes.
    PanelChecklist { action: String },
    /// Text a panel asked for with `InputAction::Custom`; delivered back as
    /// `PanelCommand::InputSubmitted`.
    PanelInput { action: String },
    /// A confirmation a panel raised with `ConfirmAction::Custom`; on accept
    /// it is delivered back as `PanelCommand::Confirmed` with this action
    /// string.
    PanelConfirm { action: String },
    /// Close editor with external changes (file changed on disk)
    CloseEditorExternal,
    /// Close editor with conflict (local changes + external changes)
    CloseEditorConflict,
    /// The remote file of the editor whose local copy is `editor_path`
    /// changed on the server, which now reports `server_mtime`: on accept
    /// the save is uploaded over it, then the editor closes if
    /// `close_after`.
    OverwriteRemoteSave {
        editor_path: PathBuf,
        server_mtime: std::time::SystemTime,
        close_after: bool,
    },
    /// Batch file operation (copy/move)
    BatchFileOperation { operation: BatchOperation },
    /// A batch stopped at its conflict question, which this answers; at any
    /// other time the app's batch state holds it.
    ContinueBatchOperation { operation: BatchOperation },
    /// Request rename pattern and apply to file
    RenameWithPattern {
        operation: BatchOperation,
        original_name: String,
        /// Rename All: the pattern names this item and every one after it.
        all: bool,
    },
    /// Override tab_size for the active editor panel (runtime only, not persisted).
    ChangeEditorTabSize,
    /// Go to a line number entered in the editor's status-bar Pos modal.
    GotoLine,
    /// Switch to next panel
    NextPanel,
    /// Switch to previous panel
    PrevPanel,
    /// Quit application (with confirmation if there are unsaved changes)
    QuitApplication,
    /// Switch to another project
    SwitchProject,
    /// Close the project open in the background at `root` (with confirmation)
    CloseProject {
        root: PathBuf,
        /// Where to return afterwards.
        from: ProjectsOrigin,
    },
    /// Move the project at `root` (or with `copy`, copy it) to the path the
    /// destination prompt is answered with
    TransferProject {
        root: PathBuf,
        copy: bool,
        /// Where to return when cancelled.
        from: ProjectsOrigin,
    },
    /// Move the project at `root` to `target`, closing panels that run
    /// processes or hold unsaved changes (with confirmation)
    ConfirmProjectMove {
        root: PathBuf,
        target: PathBuf,
        /// Where to return when refused.
        from: ProjectsOrigin,
    },
    /// Create a new project in specified directory
    NewProject,
    /// Delete the saved layout of a project (with confirmation)
    DeleteProject {
        path: PathBuf,
        /// Where to return afterwards.
        from: ProjectsOrigin,
    },
    /// Delete bookmark (with confirmation)
    DeleteBookmark {
        path: String,
        is_project: bool,
        /// Group name to restore nested menu after deletion
        group: Option<String>,
        /// Selected index in parent bookmarks submenu to restore on return
        selected: usize,
    },
    /// Edit an existing bookmark (replace old with new)
    EditBookmark {
        original_path: String,
        /// Original group of the bookmark being edited (for precise removal)
        original_group: Option<String>,
        was_project: bool,
        /// Group name to restore nested menu on return
        group: Option<String>,
        is_project: bool,
        selected: usize,
    },
    /// Delete all bookmarks in a group (with confirmation)
    DeleteBookmarkGroup {
        group: String,
        is_project: bool,
        /// Selected index in parent bookmarks submenu to restore on return
        selected: usize,
    },
    /// Point the project at `root`, whose directory is gone, at the
    /// directory the picker is answered with, its files moved there outside
    /// termide
    RelinkProject {
        root: PathBuf,
        /// Where to return afterwards.
        from: ProjectsOrigin,
    },
    /// Open Git Status panel
    OpenGitStatus,
    /// Open Git Log panel
    OpenGitLog,
    /// Git file action from File Info modal
    GitFileAction {
        /// The file path to operate on
        file_path: PathBuf,
        /// Repository root path
        repo_path: PathBuf,
        /// Whether the file is staged
        is_staged: bool,
    },
    /// Git commit action
    GitCommit {
        /// Repository root path
        repo_path: PathBuf,
    },
    /// Git revert file action (with confirmation)
    GitRevertFile {
        /// The file path to revert
        file_path: PathBuf,
        /// Repository root path
        repo_path: PathBuf,
        /// Whether the file is staged
        is_staged: bool,
    },
    /// Git revert all changes action (with confirmation)
    GitRevertAll {
        /// Repository root path
        repo_path: PathBuf,
    },
    /// Switch active panel's working directory
    SwitchDirectory,
    /// Move the focused fresh agent panel, working in `cwd` on the session
    /// log at `session`, to the picked directory
    ChangeAgentCwd {
        session: Option<PathBuf>,
        cwd: PathBuf,
    },
    /// Add a bookmark
    AddBookmark {
        /// Chosen in the Bookmarks menu, which it then goes back to; its key
        /// and the command palette go back to the panel.
        from_menu: bool,
        /// Group name to restore nested menu on return
        group: Option<String>,
        is_project: bool,
        selected: usize,
    },
    /// Go to path/URL (supports local paths and remote URLs like sftp://)
    GoToPath { current_directory: PathBuf },
    /// VFS information message (connection cancelled, error, etc.)
    VfsMessage,
    /// A file manager's remote session died: reconnect, open local home or
    /// close the panel. `ticket` names the panel that asked, which may no
    /// longer have the focus when a queued dialog is answered.
    ConnectionLost { ticket: u64 },
    /// Handle cancelled copy/move operation cleanup
    CancelCopyCleanup {
        /// Path to the partial file/directory being copied
        partial_path: PathBuf,
        /// All destination paths created during this batch operation
        all_dest_paths: Vec<PathBuf>,
        /// Whether this is a directory (true) or file (false)
        is_directory: bool,
        /// Optional batch operation to continue after handling
        batch_operation: Option<Box<BatchOperation>>,
    },
    /// Change file permissions (Unix chmod)
    ChangePermissions { file_path: PathBuf },
    /// Follow symlink — navigate to symlink target
    FollowSymlink { target_path: PathBuf },
    /// Resolve a file conflict for an OperationManager operation
    ResolveOperationConflict {
        conflict: WorkerConflict,
        /// A name picked for the item that is taken as well: the dialog
        /// asks about it, and Overwrite replaces that file.
        renamed: Option<String>,
    },
    /// The new name for the item of a worker conflict answered Rename
    RenameOperationConflict { conflict: WorkerConflict },
    /// LSP rename symbol: applies WorkspaceEdit after user confirms new name
    LspRenameSymbol {
        file_path: PathBuf,
        line: usize,
        column: usize,
    },
    /// Command palette — user chose a command by index
    CommandPalette,
    /// Git stash push — create new stash with user-provided message
    GitStashPush {
        /// Repository root path
        repo_path: PathBuf,
    },
    /// Git stash drop — drop stash entry after confirmation
    GitStashDrop {
        /// Repository root path
        repo_path: PathBuf,
        /// Stash index to drop
        index: usize,
    },
    /// Git stash rename — change stash message
    GitStashRename {
        /// Repository root path
        repo_path: PathBuf,
        /// Stash index to rename
        index: usize,
    },
    /// Git stash action — user chose an action from context menu (Pop/Apply/Drop/Diff)
    GitStashAction {
        /// Repository root path
        repo_path: PathBuf,
        /// Stash index
        index: usize,
        /// Stash ref string (e.g. "stash@{0}") for diff
        ref_str: String,
    },
    /// Create a new command via CommandConfigModal (create mode)
    CreateCommand,
    /// Edit an existing command via CommandConfigModal (edit mode)
    EditCommand {
        /// Command name / TOML key
        command_name: String,
        /// Whether the existing command comes from project-local config.
        is_project: bool,
        /// Group name for nested submenu restoration
        group: Option<String>,
        /// Selected index to restore on return
        selected: usize,
    },
    /// Start the debug launch chosen from the list `App` keeps for it
    ChooseDebugLaunch,
    /// Save the debug launch set up in the form as a project command, then
    /// start it
    DebugSetup,
    /// Run a command with user-provided parameters
    RunCommandWithParams {
        command: termide_config::commands::CommandItem,
    },
    /// A window a plugin asked for; its answer goes back to the plugin
    /// under the app's `request` number
    PluginWindow { request: u64 },
    /// Run a command of the project's `commands.toml` once the user, shown
    /// what it runs, agrees (and approve it as it is)
    ConfirmProjectCommand {
        command: termide_config::commands::CommandItem,
    },
    /// Trust the workspace at `root` with the language server of `lang`,
    /// which builds it and so runs its code, once the user agrees; its
    /// editors then start the server
    TrustLanguageWorkspace {
        lang: String,
        root: std::path::PathBuf,
    },
    /// Approve a command of the project's `commands.toml` an agent asked to
    /// launch, the user having been shown what it runs; the agent launches
    /// it again itself
    ApproveProjectCommand {
        command: termide_config::commands::CommandItem,
    },
    /// Delete a command (with confirmation)
    DeleteCommand {
        /// Command name / TOML key.
        command_name: String,
        /// Whether this is a project-local command.
        is_project: bool,
        /// Selected index in commands submenu to restore on return
        selected: usize,
    },
    /// Rename a command
    RenameCommand {
        /// Command name / TOML key.
        command_name: String,
        /// Whether this is a project-local command.
        is_project: bool,
        /// Group name for nested submenu restoration
        group: Option<String>,
        /// Selected index to restore on return
        selected: usize,
    },
    /// Create an AI resource (agent/skill/prompt); name comes from the input.
    AiCreate {
        /// Agents, skills or prompts.
        section: crate::AiSection,
        /// Create under the global config dir rather than the project.
        scope_global: bool,
    },
    /// Delete an AI resource (confirmed); `path` is the file or directory.
    AiDelete {
        section: crate::AiSection,
        path: String,
    },
    /// Rename an AI resource's file or directory; the new name comes from the
    /// input.
    AiRename {
        section: crate::AiSection,
        path: String,
    },
    /// File the sessions in `dir`, which worked in `cwd`, now gone, under
    /// the directory the picker is answered with.
    RelinkSessions { dir: PathBuf, cwd: PathBuf },
    /// Rename a bookmark (change description)
    RenameBookmark {
        path: String,
        group: Option<String>,
        is_project: bool,
        /// Selected index to restore on return
        selected: usize,
    },
    /// The Settings modal is open. It saves as it goes, so nothing waits on
    /// its result.
    Settings,
    /// Confirm-modal result for cancelling a running background operation
    /// (triggered by Escape in the operations panel).
    CancelOperation(termide_file_ops::OperationId),
    /// Confirm-modal result for replacing every content-search match in the
    /// active file-manager panel with the given text.
    ReplaceInContent { replace_with: String },
    /// Confirm-modal result for saving the active binary (hex) editor to disk.
    SaveBinary,
    /// Result of the DB single-column filter modal. The result value carries
    /// the column/operator/value; it is applied to the active DB panel.
    DbFilter,
    /// Row editor for the database panel. Carries the grid row it was opened
    /// for (updates address that row) and the precomputed copy formats, so a
    /// copy action needs no call back into the panel.
    DbRowEdit {
        row: usize,
        tsv: String,
        json: String,
        insert: String,
    },
    /// Result of the DB connection-lost recovery dialog: the chosen button's
    /// action id ("reconnect" / "close") is routed to the active DB panel.
    DbConnectionError,
}
