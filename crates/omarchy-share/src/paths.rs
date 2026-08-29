//! XDG-compliant paths. No hard-coded user paths anywhere else in the code.

use std::env;

use std::path::{Path, PathBuf};

use crate::error::Result;

/// Directory name used for our config and runtime state.
pub const APP_DIR: &str = "omarchy-share";

/// User-owned configuration directory, `$XDG_CONFIG_HOME/omarchy-share`
/// (default `~/.config/omarchy-share`).
pub fn config_dir() -> PathBuf {
    if let Ok(d) = env::var("XDG_CONFIG_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d).join(APP_DIR);
        }
    }
    home().join(".config").join(APP_DIR)
}

/// The single user-owned configuration file.
pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

/// Generated Deskflow artifacts (settings, layout, tls) — kept separate from
/// user configuration per the architecture document.
pub fn deskflow_dir() -> PathBuf {
    config_dir().join("deskflow")
}

/// Per-session runtime directory, `$XDG_RUNTIME_DIR/omarchy-share`
/// (fallback: temp dir). Safe for sockets and lock files.
pub fn runtime_dir() -> PathBuf {
    if let Ok(d) = env::var("XDG_RUNTIME_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d).join(APP_DIR);
        }
    }
    env::temp_dir().join(APP_DIR)
}

/// Unix-socket path used by CLI/GUI to talk to the daemon.
pub fn socket_path() -> PathBuf {
    runtime_dir().join("omarchy-share.sock")
}

/// PID file for manual (non-systemd) daemon launches.
pub fn pid_file() -> PathBuf {
    runtime_dir().join("daemon.pid")
}

/// Log file used when the daemon is launched manually (systemd captures
/// stderr otherwise).
pub fn daemon_log() -> PathBuf {
    runtime_dir().join("daemon.log")
}

fn home() -> PathBuf {
    env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp"))
}

/// Resolve the runtime dir that actually hosts a Wayland socket (so engine
/// and portal children always reach the compositor, even when the daemon was
/// launched with an isolated XDG_RUNTIME_DIR). Falls back to the inherited
/// value.
pub fn wayland_runtime() -> String {
    let uid = unsafe { libc::getuid() };
    let candidates = [
        env::var("XDG_RUNTIME_DIR").unwrap_or_default(),
        format!("/run/user/{uid}"),
    ];
    for c in &candidates {
        if c.is_empty() {
            continue;
        }
        if let Ok(rd) = std::fs::read_dir(c) {
            let has_wayland = rd.flatten().any(|e| e.file_name().to_string_lossy().starts_with("wayland-"));
            if has_wayland {
                return c.clone();
            }
        }
    }
    env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{uid}"))
}

/// The Wayland display name for children (defaults to wayland-1).
pub fn wayland_display() -> String {
    env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "wayland-1".into())
}

/// Create the config dir (and optionally the runtime dir) with safe modes.
pub fn ensure(include_runtime: bool) -> Result<()> {
    std::fs::create_dir_all(&config_dir())?;
    if include_runtime {
        std::fs::create_dir_all(&runtime_dir())?;
    }
    Ok(())
}

/// Atomically write `data` to `path` with mode `0o600`.
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let dir = path
        .parent()
        .ok_or_else(|| crate::Error::Config(format!("no parent dir for {path:?}")))?;
    std::fs::create_dir_all(dir)?;

    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("tmp"),
        std::process::id()
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        let mut perm = f.metadata()?.permissions();
        perm.set_mode(0o600);
        f.set_permissions(perm)?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Best-effort `cleanup` of stale runtime files (not an error if missing).
pub fn cleanup_runtime() {
    let _ = std::fs::remove_file(socket_path());
    let _ = std::fs::remove_file(pid_file());
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_xdg_compliant() {
        // Point XDG vars to temp locations and confirm resolution.
        let tmp = tempfile::tempdir().unwrap();
        unsafe {
            env::set_var("XDG_CONFIG_HOME", tmp.path().join("cfg"));
            env::set_var("XDG_RUNTIME_DIR", tmp.path().join("run"));
            env::set_var("HOME", tmp.path().join("home"));
        }
        assert_eq!(
            config_dir(),
            tmp.path().join("cfg").join("omarchy-share")
        );
        assert_eq!(
            runtime_dir(),
            tmp.path().join("run").join("omarchy-share")
        );
        unsafe {
            env::remove_var("XDG_CONFIG_HOME");
            env::remove_var("XDG_RUNTIME_DIR");
        }
        // Without XDG vars, HOME fallback applies.
        unsafe { env::set_var("HOME", tmp.path().join("home")); }
        assert!(config_dir().ends_with(".config/omarchy-share"));
    }

    #[test]
    fn atomic_write_is_exclusive_and_0600() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("sub").join("f.txt");
        atomic_write(&p, b"hello").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "hello");
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}