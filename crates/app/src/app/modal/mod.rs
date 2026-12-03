//! Modal result handlers for the application.
//!
//! These modules handle the results of modal dialogs.

mod batch_conflict;
mod batch_handler;
mod batch_symlink;
mod batch_transfer;
mod bookmark_handler;
mod command_handler;
mod command_palette_handler;
mod confirm_handler;
mod git_handler;
mod input_handler;
mod pack_handler;
mod path_handler;
mod path_suggestions;
mod remote_destination;
mod select_handler;
mod unpack_handler;

pub(in crate::app) use path_suggestions::PathSuggestions;
pub(in crate::app) use remote_destination::DestinationResolves;
pub(in crate::app) use select_handler::cancel_copy_buttons;
