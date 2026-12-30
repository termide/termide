//! The remote end of an upload, shared by the remote providers.
//!
//! New content goes to a hidden sibling of the file it is for and takes its
//! place only once whole, so a cancelled, failed or cut upload leaves the
//! file it was to replace as it was. The remote half of
//! [`local_part`](crate::local_part).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{VfsError, VfsResult};
use crate::types::remote_path_text;
#[cfg(any(feature = "ftp", feature = "smb", feature = "nfs"))]
use crate::types::{VfsFileType, VfsMetadata};

/// Marks the name of an upload under way.
pub(crate) const PART: &str = "termide-part";
/// Marks the name of a file stepping aside for its replacement.
const OLD: &str = "termide-old";

/// How much of a file's name its siblings repeat, in bytes: with the tag
/// they stay within the 255 most file systems allow.
const SIBLING_STEM: usize = 180;

/// A hidden name next to `remote`, unique to this transfer:
/// `.name.<tag>.<pid>-<n>`.
pub(crate) fn sibling(remote: &Path, tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = remote.file_name().unwrap_or_default().to_string_lossy();
    let mut end = name.len().min(SIBLING_STEM);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &name[..end];
    remote.with_file_name(format!(".{stem}.{tag}.{}-{n}", std::process::id()))
}

/// The renames that put a part in place.
pub(crate) trait Swap {
    /// Give `from` the free name `to`.
    fn rename(&mut self, from: &Path, to: &Path) -> VfsResult<()>;
    /// Put `from` in place of the file `to` in one step. `false` when the
    /// server has no such step, with both files as they were.
    fn rename_over(&mut self, from: &Path, to: &Path) -> VfsResult<bool>;
    fn remove(&mut self, file: &Path) -> VfsResult<()>;
}

/// Give the whole `part` the name `target`, in place of the file there when
/// it `replaces` one. Where the server cannot swap them in one step, the old
/// file steps aside for the moment of the swap and comes back if it fails.
/// The part is gone afterwards either way.
pub(crate) fn put_in_place(
    server: &mut impl Swap,
    part: &Path,
    target: &Path,
    replaces: bool,
) -> VfsResult<()> {
    if replaces {
        match server.rename_over(part, target) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => {
                let _ = server.remove(part);
                return Err(e);
            }
        }
    }
    // Named as the part is: the server has shown it takes such a name.
    let aside = replaces.then(|| {
        let name = part.file_name().unwrap_or_default().to_string_lossy();
        target.with_file_name(name.replace(PART, OLD))
    });
    if let Some(aside) = &aside {
        if let Err(e) = server.rename(target, aside) {
            let _ = server.remove(part);
            return Err(e);
        }
    }
    if let Err(e) = server.rename(part, target) {
        let _ = server.remove(part);
        if let Some(aside) = &aside {
            if let Err(back) = server.rename(aside, target) {
                // The original is not lost, only renamed: say where it is.
                return Err(VfsError::RemoteError {
                    message: format!(
                        "{e}; the original is kept as {} (could not rename it back: {back})",
                        remote_path_text(aside)
                    ),
                });
            }
        }
        return Err(e);
    }
    if let Some(aside) = &aside {
        if let Err(e) = server.remove(aside) {
            log::warn!(
                "Could not remove the replaced {}: {e}",
                remote_path_text(aside)
            );
        }
    }
    Ok(())
}

/// Where an upload's content is written.
#[cfg(any(feature = "ftp", feature = "smb", feature = "nfs"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dest {
    /// A new file, with the permission bits of the one it is to replace.
    Part { mode: Option<u32> },
    /// The final name, emptying the file there.
    Final,
}

/// Why an upload's content was not written.
#[cfg(any(feature = "ftp", feature = "smb", feature = "nfs"))]
#[derive(Debug)]
pub(crate) enum NotWritten {
    /// The server will not have a file of that name there; nothing was
    /// touched.
    Refused(VfsError),
    /// The file could not be opened for another reason; nothing was touched.
    NotOpened(VfsError),
    /// The file was opened, and holds part of the content at most.
    Cut(VfsError),
}

/// What [`upload_whole`] asks of a provider, for one upload.
#[cfg(any(feature = "ftp", feature = "smb", feature = "nfs"))]
pub(crate) trait Uploading: Swap {
    /// What has the name `target`, a link not followed; `None` when free.
    fn existing(&mut self, target: &Path) -> VfsResult<Option<VfsMetadata>>;
    /// Write the whole content to `path`.
    fn write(&mut self, path: &Path, into: Dest) -> Result<(), NotWritten>;
    /// Give `part` exactly the permission bits `mode`.
    fn set_mode(&mut self, part: &Path, mode: u32) -> VfsResult<()>;
    /// Whether the user has cancelled the upload.
    fn cancelled(&self) -> bool;
}

/// Upload to `target` through a part beside it.
///
/// - What is there but is no regular file (a link) is written through, not
///   replaced.
/// - A server may refuse the part: hidden names are forbidden on some, and a
///   directory may let its files be written but none be added. A visible
///   name is tried next, then `target` itself is written, as the only way
///   left. That is the one case where a cut upload costs the old content.
#[cfg(any(feature = "ftp", feature = "smb", feature = "nfs"))]
pub(crate) fn upload_whole(server: &mut impl Uploading, target: &Path) -> VfsResult<()> {
    let existing = server.existing(target)?;
    if let Some(meta) = &existing {
        // A read-only attribute, not a mode: it cannot be put on the part,
        // and a rename would get around it.
        if meta.readonly && meta.permissions.is_none() {
            return Err(VfsError::PermissionDenied {
                path: remote_path_text(target).into(),
            });
        }
    }
    let regular = existing
        .as_ref()
        .is_none_or(|meta| meta.file_type == VfsFileType::File);
    if regular {
        let mode = existing
            .as_ref()
            .and_then(|meta| meta.permissions)
            .map(|mode| mode & 0o7777);
        let hidden = sibling(target, PART);
        let name = hidden.file_name().unwrap_or_default().to_string_lossy();
        let visible = target.with_file_name(name.trim_start_matches('.'));
        for part in [hidden.as_path(), visible.as_path()] {
            match server.write(part, Dest::Part { mode }) {
                Ok(()) => {}
                Err(NotWritten::Refused(e)) => {
                    log::info!("{}: refused by the server: {e}", remote_path_text(part));
                    continue;
                }
                Err(NotWritten::NotOpened(e)) => return Err(e),
                Err(NotWritten::Cut(e)) => {
                    let _ = server.remove(part);
                    return Err(e);
                }
            }
            if let Some(mode) = mode {
                if let Err(e) = server.set_mode(part, mode) {
                    let _ = server.remove(part);
                    return Err(VfsError::RemoteError {
                        message: format!(
                            "{}: could not keep its mode {mode:o}: {e}",
                            remote_path_text(target)
                        ),
                    });
                }
            }
            // The last piece may be long sent when the server has taken it
            // all: a cancel meanwhile still counts.
            if server.cancelled() {
                let _ = server.remove(part);
                return Err(VfsError::Cancelled);
            }
            return put_in_place(server, part, target, existing.is_some());
        }
        log::warn!(
            "{}: written in place, the server takes no file beside it",
            remote_path_text(target)
        );
    }
    match server.write(target, Dest::Final) {
        Ok(()) => Ok(()),
        Err(NotWritten::Refused(e) | NotWritten::NotOpened(e)) => Err(e),
        Err(NotWritten::Cut(e)) => {
            // Only what this upload made is taken away.
            if existing.is_none() {
                let _ = server.remove(target);
            }
            Err(e)
        }
    }
}

#[cfg(all(test, any(feature = "ftp", feature = "smb", feature = "nfs")))]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A server's one directory: names and what they hold.
    #[derive(Default)]
    struct Server {
        files: BTreeMap<String, String>,
        links: Vec<String>,
        mode: Option<u32>,
        readonly: bool,
        /// Renames onto a taken name are refused, in one step or not.
        no_replace: bool,
        no_hidden: bool,
        no_new: bool,
        /// Uploads stop half way.
        cut: bool,
        /// The cancel comes once the whole content is sent.
        cancelled: bool,
        /// The part cannot be renamed.
        stuck: bool,
        modes_set: Vec<(String, u32)>,
    }

    fn name(path: &Path) -> String {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    fn refused() -> VfsError {
        VfsError::RemoteError {
            message: "refused".into(),
        }
    }

    impl Swap for Server {
        fn rename(&mut self, from: &Path, to: &Path) -> VfsResult<()> {
            let (from, to) = (name(from), name(to));
            if self.files.contains_key(&to)
                || (self.stuck && from.contains(PART))
                || (self.no_hidden && to.starts_with('.'))
            {
                return Err(refused());
            }
            let held = self.files.remove(&from).ok_or_else(refused)?;
            self.files.insert(to, held);
            Ok(())
        }
        fn rename_over(&mut self, from: &Path, to: &Path) -> VfsResult<bool> {
            if self.no_replace {
                return Ok(false);
            }
            let held = self.files.remove(&name(from)).ok_or_else(refused)?;
            self.files.insert(name(to), held);
            Ok(true)
        }
        fn remove(&mut self, file: &Path) -> VfsResult<()> {
            self.files.remove(&name(file)).map(drop).ok_or_else(refused)
        }
    }

    impl Uploading for Server {
        fn existing(&mut self, target: &Path) -> VfsResult<Option<VfsMetadata>> {
            Ok(self.files.contains_key(&name(target)).then(|| {
                let mut meta = VfsMetadata::file(3);
                meta.permissions = self.mode;
                meta.readonly = self.readonly;
                if self.links.contains(&name(target)) {
                    meta.file_type = VfsFileType::Symlink;
                }
                meta
            }))
        }
        fn write(&mut self, path: &Path, _: Dest) -> Result<(), NotWritten> {
            let name = name(path);
            let taken = self.files.contains_key(&name);
            if !taken && (self.no_new || self.no_hidden && name.starts_with('.')) {
                return Err(NotWritten::Refused(refused()));
            }
            if self.cut {
                self.files.insert(name, "ne".into());
                return Err(NotWritten::Cut(VfsError::Cancelled));
            }
            self.files.insert(name, "new".into());
            Ok(())
        }
        fn set_mode(&mut self, part: &Path, mode: u32) -> VfsResult<()> {
            self.modes_set.push((name(part), mode));
            Ok(())
        }
        fn cancelled(&self) -> bool {
            self.cancelled
        }
    }

    fn holding_old() -> Server {
        Server {
            files: [("f".to_string(), "old".to_string())].into(),
            ..Default::default()
        }
    }

    fn upload(server: &mut Server) -> VfsResult<()> {
        upload_whole(server, Path::new("/d/f"))
    }

    fn held(server: &Server) -> Vec<(&str, &str)> {
        server
            .files
            .iter()
            .map(|(name, held)| (name.as_str(), held.as_str()))
            .collect()
    }

    #[test]
    fn a_cut_upload_leaves_the_old_file_and_no_part() {
        for no_hidden in [false, true] {
            let mut server = holding_old();
            (server.cut, server.no_hidden) = (true, no_hidden);
            assert!(matches!(upload(&mut server), Err(VfsError::Cancelled)));
            assert_eq!(held(&server), [("f", "old")]);
        }
        let mut server = Server {
            cut: true,
            ..Default::default()
        };
        assert!(upload(&mut server).is_err());
        assert!(held(&server).is_empty());
    }

    #[test]
    fn a_cancel_after_the_last_piece_leaves_the_old_file() {
        let mut server = holding_old();
        server.cancelled = true;
        assert!(matches!(upload(&mut server), Err(VfsError::Cancelled)));
        assert_eq!(held(&server), [("f", "old")]);
    }

    #[test]
    fn a_whole_upload_replaces_the_file_and_keeps_its_mode() {
        for (no_replace, no_hidden) in [(false, false), (true, false), (true, true)] {
            let mut server = holding_old();
            (server.no_replace, server.no_hidden) = (no_replace, no_hidden);
            server.mode = Some(0o640);
            upload(&mut server).unwrap();
            assert_eq!(held(&server), [("f", "new")]);
            assert!(matches!(&server.modes_set[..], [(part, 0o640)] if part.contains(PART)));
        }
    }

    #[test]
    fn a_failed_swap_brings_the_old_file_back() {
        let mut server = holding_old();
        (server.no_replace, server.stuck) = (true, true);
        assert!(upload(&mut server).is_err());
        assert_eq!(held(&server), [("f", "old")]);
    }

    #[test]
    fn a_directory_taking_no_new_file_still_has_its_files_written() {
        let mut server = holding_old();
        server.no_new = true;
        upload(&mut server).unwrap();
        assert_eq!(held(&server), [("f", "new")]);
    }

    #[test]
    fn a_link_is_written_through_and_never_removed() {
        let mut server = holding_old();
        server.links.push("f".into());
        server.no_replace = true;
        upload(&mut server).unwrap();
        assert_eq!(held(&server), [("f", "new")]);
        assert!(server.modes_set.is_empty());
        server.cut = true;
        assert!(upload(&mut server).is_err());
        assert_eq!(held(&server), [("f", "ne")]);
    }

    #[test]
    fn a_read_only_file_is_not_replaced() {
        let mut server = holding_old();
        server.readonly = true;
        assert!(matches!(
            upload(&mut server),
            Err(VfsError::PermissionDenied { .. })
        ));
        assert_eq!(held(&server), [("f", "old")]);
    }

    #[test]
    fn a_sibling_of_a_long_name_fits_a_file_system() {
        let long = "я".repeat(127);
        let part = sibling(Path::new(&format!("/d/{long}")), PART);
        assert_eq!(part.parent(), Some(Path::new("/d")));
        assert!(name(&part).len() <= 255);
        assert!(name(&part).starts_with(".я"));
    }
}
