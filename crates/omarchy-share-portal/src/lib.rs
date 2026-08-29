//! Omarchy Share portal backend.
//!
//! Implements `org.freedesktop.impl.portal.RemoteDesktop` so that
//! xdg-desktop-portal can serve `org.freedesktop.portal.RemoteDesktop` to
//! deskflow on Hyprland (which has no RemoteDesktop portal backend). Each
//! session gets an EIS (libeis) host; deskflow is its libei sender client.
//! EIS devices are bridged to Hyprland via `zwlr_virtual_pointer_v1` and
//! `zwp_virtual_keyboard_v1`.

pub mod eis_host;
pub mod eis_sys;
pub mod inject;
pub mod keymap;
pub mod portal;

pub use inject::Injector;

/// Well-known D-Bus name and object path for the impl backend.
pub const DBUS_NAME: &str = "org.freedesktop.impl.portal.desktop.omarchy-share";
pub const DBUS_PATH: &str = "/org/freedesktop/portal/desktop";
pub const PORTAL_FILE_NAME: &str = "omarchy-share.portal";

/// Where user-level `.portal` files live.
pub fn portal_file_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    std::path::PathBuf::from(home)
        .join(".local/share/xdg-desktop-portal/portals")
        .join(PORTAL_FILE_NAME)
}

pub const PORTAL_FILE_CONTENT: &str = "[portal]
DBusName=org.freedesktop.impl.portal.desktop.omarchy-share
Interfaces=org.freedesktop.impl.portal.RemoteDesktop;
UseIn=Hyprland;
";