//! Clipboard sync (plain text) over the control channel using wl-clipboard.
//!
//! Polling design: read `wl-paste` every ~600 ms and diff against the last
//! seen local value. Text that we ourselves applied (from a peer) is
//! recorded so it is never re-broadcast (no loops). Only UTF-8 text is
//! synchronized; images and other types are silently ignored.

use std::process::Command;
use std::time::Duration;

use tracing::{debug, warn};

/// Pure, testable watchdog step.
///
/// `current` is the freshly read clipboard value. Returns `Some` when this
/// is a genuinely new *local* change that should be broadcast, or `None`
/// when it is unchanged or was caused by our own apply.
pub fn watch_step(
    last_local: &mut Option<String>,
    last_applied: &Option<String>,
    current: &str,
) -> Option<String> {
    let current = current.to_string();
    if last_applied.as_deref() == Some(current.as_str()) {
        // Our own apply coming back through the poll: acknowledge and stop.
        *last_local = Some(current);
        return None;
    }
    if last_local.as_deref() == Some(current.as_str()) {
        return None;
    }
    *last_local = Some(current.clone());
    Some(current)
}

/// Testable guard for inbound text: return false (drop) when we already
/// applied exactly this text (duplicate delivery).
pub fn should_accept(last_applied: &mut Option<String>, text: &str) -> bool {
    if last_applied.as_deref() == Some(text) {
        false
    } else {
        *last_applied = Some(text.to_string());
        true
    }
}

/// Maximum clipboard payload we synchronize (bytes).
pub const MAX_TEXT: usize = 512 * 1024;

/// Cross-thread clipboard sync state (loop prevention).
#[derive(Debug, Default)]
pub struct SyncState {
    pub last_local: Option<String>,
    pub last_applied: Option<String>,
}

/// Read the current text clipboard via `wl-paste`. Returns `None` when the
/// clipboard holds no readable text (or the tool is missing).
pub fn read_clipboard_cmd() -> Option<String> {
    let mut cmd = Command::new("wl-paste");
    cmd.arg("-n");
    cmd.env("XDG_RUNTIME_DIR", omarchy_share::paths::wayland_runtime())
        .env("WAYLAND_DISPLAY", omarchy_share::paths::wayland_display());
    match omarchy_share::deskflow::run_checked(cmd, Duration::from_secs(3)) {
        Ok(Some(t)) => Some(t),
        Ok(None) => None,
        Err(e) => {
            debug!("wl-paste: {e}");
            None
        }
    }
}

/// Apply text to the local clipboard via `wl-copy` (single subprocess with
/// captured stdin, no shell).
pub fn apply_text(text: &str) -> bool {
    let mut child = match Command::new("wl-copy")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .env("XDG_RUNTIME_DIR", omarchy_share::paths::wayland_runtime())
        .env("WAYLAND_DISPLAY", omarchy_share::paths::wayland_display())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            warn!("wl-copy spawn failed: {e}");
            return false;
        }
    };
    use std::io::Write;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
        let _ = stdin.flush();
    }
    match child.wait() {
        Ok(status) => status.success(),
        Err(e) => {
            warn!("wl-copy wait failed: {e}");
            false
        }
    }
}

/// One poll cycle: read, diff, and (if new) hand the text to `emit`.
pub fn poll_once(
    last_local: &mut Option<String>,
    last_applied: &Option<String>,
    emit: &mut dyn FnMut(&str),
) {
    let Some(text) = read_clipboard_cmd() else {
        return;
    };
    if text.len() > MAX_TEXT {
        debug!("clipboard too large ({} bytes); skipping sync", text.len());
        return;
    }
    if let Some(new) = watch_step(last_local, last_applied, &text) {
        emit(&new);
    }
}


fn read_clipboard_cmd_impl() -> Option<String> {
    let mut cmd = Command::new("wl-paste");
    cmd.arg("-n");
    match omarchy_share::deskflow::run_checked(cmd, Duration::from_secs(3)) {
        Ok(Some(t)) => Some(t),
        Ok(None) => None,
        Err(e) => {
            debug!("wl-paste: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_change_is_reported_once() {
        let mut local = None;
        let applied = None;
        assert_eq!(watch_step(&mut local, &applied, "hello").as_deref(), Some("hello"));
        assert_eq!(watch_step(&mut local, &applied, "hello"), None);
        assert_eq!(watch_step(&mut local, &applied, "hello2").as_deref(), Some("hello2"));
    }

    #[test]
    fn own_apply_never_loops() {
        let mut local = None;
        let mut applied = None;
        // a remote applies "x" on the other machine; back home we apply it
        assert!(should_accept(&mut applied, "x"));
        // our poll sees "x" and must not rebroadcast
        assert_eq!(watch_step(&mut local, &applied, "x"), None);
        // another real change still flows
        assert_eq!(watch_step(&mut local, &applied, "y").as_deref(), Some("y"));
    }

    #[test]
    fn duplicate_inbound_dropped() {
        let mut applied = None;
        assert!(should_accept(&mut applied, "dup"));
        assert!(!should_accept(&mut applied, "dup"));
        assert!(should_accept(&mut applied, "dup2"));
    }

    #[test]
    fn unicode_passthrough() {
        let mut local = None;
        let applied = None;
        let text = "中文 multiline\nline2\nend";
        assert_eq!(watch_step(&mut local, &applied, text).as_deref(), Some(text));
    }
}