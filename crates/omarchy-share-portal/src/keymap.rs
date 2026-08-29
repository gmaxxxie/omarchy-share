//! XKB keymap building (for the EIS keyboard device and the Wayland
//! virtual keyboard), passed as anonymous memfd files.

use tracing::warn;

/// The keymap sent to both deskflow (EIS) and Hyprland (virtual keyboard).
pub struct Keymap {
    /// memfd holding the keymap string (kept open; dup'd when needed).
    pub fd: std::os::unix::io::RawFd,
    pub size: usize,
}

impl Drop for Keymap {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

/// Build a keymap with xkbcommon (rules `evdev`, layout from
/// `XKB_DEFAULT_LAYOUT` or `us`) and place it into an anonymous memfd.
pub fn build(layout: Option<&str>) -> Option<Keymap> {
    let ctx = xkbcommon::xkb::Context::new(xkbcommon::xkb::CONTEXT_NO_FLAGS);
    let layout = layout.unwrap_or("us");
    let keymap = xkbcommon::xkb::Keymap::new_from_names(
        &ctx,
        "evdev",
        "pc105",
        layout,
        "",
        None,
        xkbcommon::xkb::KEYMAP_COMPILE_NO_FLAGS,
    )?;
    let keymap_str = keymap.get_as_string(xkbcommon::xkb::KEYMAP_FORMAT_TEXT_V1);
    let bytes = keymap_str.as_bytes();

    let fd = unsafe { libc::memfd_create(c"os-share-keymap".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        warn!("memfd_create failed: {}", std::io::Error::last_os_error());
        return None;
    }
    let mut written = 0usize;
    while written < bytes.len() {
        let n = unsafe {
            libc::write(
                fd,
                bytes[written..].as_ptr().cast(),
                bytes.len() - written,
            )
        };
        if n < 0 {
            warn!("keymap memfd write failed: {}", std::io::Error::last_os_error());
            unsafe { libc::close(fd) };
            return None;
        }
        written += n as usize;
    }
    let dup = unsafe { libc::dup(fd) };
    unsafe { libc::close(fd) };
    if dup < 0 {
        warn!("keymap dup failed");
        return None;
    }
    Some(Keymap {
        fd: dup,
        size: bytes.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_non_empty_keymap() {
        let km = build(Some("us"));
        assert!(km.is_some(), "xkbcommon keymap compile should succeed");
        let km = km.unwrap();
        assert!(km.size > 100);
    }
}