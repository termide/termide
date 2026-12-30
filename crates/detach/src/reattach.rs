//! The hosted side of a reattach.
//!
//! The daemon signals the termide it hosts with SIGUSR1 when a client
//! attaches. A signal handler can do almost nothing safely, so it only sets a
//! flag; the event loop picks it up on its next tick and does the real work —
//! re-entering terminal modes, refreshing capabilities and repainting.

use anyhow::{Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{daemon, paths};

static REATTACH_REQUESTED: AtomicBool = AtomicBool::new(false);

/// SIGUSR1 handler.
///
/// Storing to an atomic is async-signal-safe; nothing else here is, which is
/// why the handler does nothing else.
extern "C" fn on_sigusr1(_signal: libc::c_int) {
    REATTACH_REQUESTED.store(true, Ordering::SeqCst);
}

/// Ignore SIGUSR1 so that it can never act on its default disposition.
///
/// The default disposition of SIGUSR1 is to *terminate the process*. The
/// daemon signals a hosted termide the moment a client attaches, which can be
/// long before that termide has finished starting and installed a handler. The
/// daemon calls this before spawning: an ignored signal stays ignored across
/// fork and exec, so the hosted process is born immune to it.
///
/// Blocking the signal instead would keep it pending, but `portable-pty`
/// empties the signal mask of what it spawns. An attach that comes before the
/// handler is found by [`install_handler`] another way.
pub fn ignore_signal() -> Result<()> {
    use nix::sys::signal::{signal, SigHandler, Signal};
    // SAFETY: SIG_IGN installs no handler code.
    unsafe { signal(Signal::SIGUSR1, SigHandler::SigIgn) }.context("Failed to ignore SIGUSR1")?;
    Ok(())
}

/// Start listening for reattach signals. A no-op outside a detached instance.
///
/// Until it runs SIGUSR1 is ignored. The daemon writes down the client's
/// terminal before it signals, so a client that attached meanwhile has left
/// that file, and is taken as a request here.
pub fn install_handler() -> Result<()> {
    let Some(id) = daemon::hosted_instance_id() else {
        return Ok(());
    };

    use nix::sys::signal::{sigaction, SaFlags, SigAction, SigHandler, SigSet, Signal};
    let action = SigAction::new(
        SigHandler::Handler(on_sigusr1),
        // SA_RESTART so the signal does not surface as EINTR in the middle of
        // a read the event loop is doing; the flag is checked on the next tick
        // either way.
        SaFlags::SA_RESTART,
        SigSet::empty(),
    );
    // SAFETY: the handler only stores to a static atomic.
    unsafe { sigaction(Signal::SIGUSR1, &action) }
        .context("Failed to install the SIGUSR1 handler")?;

    // Looked for only now: a client that attaches after this is signalled.
    if paths::term_path(&id)?.exists() {
        REATTACH_REQUESTED.store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// Consume a pending reattach request, if one arrived.
pub fn take_request() -> bool {
    REATTACH_REQUESTED.swap(false, Ordering::SeqCst)
}

/// What the terminal on the other end of the current attach looks like.
pub struct ClientTerminal {
    pub term: String,
    /// The client's terminal answered the Kitty keyboard-protocol query.
    pub kitty: bool,
    /// The client is on the far side of an SSH connection.
    pub via_ssh: bool,
    /// The client's terminal widens a text-presentation emoji after U+FE0F.
    pub vs16_wide: bool,
}

/// Adopt the terminal facts reported by the client that just attached.
///
/// The hosted process inherited `$TERM` from whichever terminal started the
/// instance, and it cannot probe for keyboard capabilities at all: the far end
/// of its PTY is the daemon, which answers no capability query, so a probe
/// there always reports "unsupported" and every `Alt+<letter>` binding quietly
/// stops working on macOS. Both facts therefore come from the client.
///
/// Setting `$TERM` here is also what makes every shell spawned afterwards see
/// the right terminal.
pub fn adopt_client_terminal() -> Option<ClientTerminal> {
    let id = daemon::hosted_instance_id()?;
    let path = paths::term_path(&id).ok()?;
    let text = std::fs::read_to_string(path).ok()?;

    let mut lines = text.lines();
    let term = lines.next()?.trim().to_string();
    if term.is_empty() {
        return None;
    }

    let mut kitty = false;
    let mut via_ssh = false;
    let mut vs16_wide = false;
    for line in lines {
        match line.split_once('=') {
            Some(("kitty", v)) => kitty = v.trim() == "1",
            Some(("ssh", v)) => via_ssh = v.trim() == "1",
            Some(("vs16", v)) => vs16_wide = v.trim() == "1",
            _ => {}
        }
    }

    // SAFETY: called from the event loop, before any thread this process
    // spawns reads TERM for a child it is about to exec.
    unsafe { std::env::set_var("TERM", &term) };

    Some(ClientTerminal {
        term,
        kitty,
        via_ssh,
        vs16_wide,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    /// A client that attaches before the hosted termide has its handler
    /// signals a process that must live through it, spawned as the daemon
    /// spawns it.
    #[test]
    fn a_hosted_process_survives_an_attach_before_its_handler() {
        ignore_signal().unwrap();
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "kill -USR1 $$; exit 7"]);
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        assert_eq!(child.wait().unwrap().exit_code(), 7);
    }
}
