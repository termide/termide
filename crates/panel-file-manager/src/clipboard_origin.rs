//! Which server the paths on the clipboard were copied from.
//!
//! A remote panel copies its entries as plain paths, which name no server.
//! Without this a paste could only guess one from the panels open by then.

use std::path::PathBuf;
use std::sync::Mutex;

use termide_state::SourceLocation;
use termide_ui::clipboard;

/// The last copy a panel made.
struct Origin {
    paths: Vec<PathBuf>,
    location: SourceLocation,
    /// See [`clipboard::pasteboard_change_count`]: a copy made elsewhere
    /// since then is not this one, whatever its text.
    change_count: Option<isize>,
}

static ORIGIN: Mutex<Option<Origin>> = Mutex::new(None);

/// `paths`, just put on the clipboard, live at `location`.
pub(crate) fn record(paths: Vec<PathBuf>, location: SourceLocation) {
    if let Ok(mut origin) = ORIGIN.lock() {
        *origin = Some(Origin {
            paths,
            location,
            change_count: clipboard::pasteboard_change_count(),
        });
    }
}

/// Where `paths`, taken from the clipboard, live: where they were copied, or
/// [`SourceLocation::Unknown`] when no panel of this termide did it last.
pub(crate) fn of(paths: &[PathBuf]) -> SourceLocation {
    let Ok(origin) = ORIGIN.lock() else {
        return SourceLocation::Unknown;
    };
    match origin.as_ref() {
        Some(origin)
            if origin.paths == paths
                && origin.change_count == clipboard::pasteboard_change_count() =>
        {
            origin.location.clone()
        }
        _ => SourceLocation::Unknown,
    }
}
