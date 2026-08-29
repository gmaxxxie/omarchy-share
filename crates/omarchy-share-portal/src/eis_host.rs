//! EIS host: one per portal session. deskflow is the libei sender client;
//! this side runs libeis, advertises a pointer/keyboard device, and forwards
//! the client's events into the Wayland [`Injector`].

use std::ffi::CString;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::eis_sys::*;
use crate::inject::{Axis, Injector};
use crate::keymap::Keymap;
use tracing::{debug, error, info, warn};

/// Normalized range used for absolute pointer coordinates.
const ABS_SIZE: u32 = 65_535;

/// Button mapping, libei event button (1=left,2=middle,3=right,8..) → evdev.
fn evdev_button(ei_button: u32) -> u32 {
    match ei_button {
        1 => 0x110, // BTN_LEFT
        2 => 0x112, // BTN_MIDDLE
        3 => 0x111, // BTN_RIGHT
        4 => 0x118, // BTN_SIDE
        5 => 0x119, // BTN_EXTRA
        other => 0x110 + other, // best effort
    }
}

/// A live EIS session bridged into the Wayland injector.
pub struct EisHost {
    context: *mut eis,
    injector: Injector,
    stop: Arc<AtomicBool>,
    client_connected: AtomicBool,
}

unsafe impl Send for EisHost {}
unsafe impl Sync for EisHost {}

impl EisHost {
    /// Create a new EIS context + the app-facing file descriptor (the other
    /// end of the connection), plus a fresh Wayland injector.
    pub fn new() -> io::Result<(EisHost, std::os::unix::io::RawFd)> {
        let context = unsafe { eis_new(std::ptr::null_mut()) };
        if context.is_null() {
            return Err(io::Error::other("eis_new failed"));
        }
        unsafe { eis_log_set_priority(context, 10) }; // EI_LOG_PRIORITY_DEBUG
        if unsafe { eis_setup_backend_fd(context) } < 0 {
            return Err(io::Error::other("eis_setup_backend_fd failed"));
        }
        let app_fd = unsafe { eis_backend_fd_add_client(context) };
        if app_fd < 0 {
            return Err(io::Error::other("eis_backend_fd_add_client failed"));
        }
        let injector = Injector::connect().map_err(io::Error::other)?;
        info!("EIS session up (app fd {app_fd})");
        Ok((
            EisHost {
                context,
                injector,
                stop: Arc::new(AtomicBool::new(false)),
                client_connected: AtomicBool::new(false),
            },
            app_fd,
        ))
    }

    /// Run the dispatch loop on this thread until stopped or disconnected.
    pub fn run(&self) {
        let eis_fd = unsafe { eis_get_fd(self.context) };
        if eis_fd < 0 {
            error!("eis_get_fd failed");
            return;
        }
        debug!("EIS dispatch loop on fd {eis_fd}");

        // Keymap for the keyboard device (shared by EIS and virtual keyboard).
        let layout = std::env::var("XKB_DEFAULT_LAYOUT")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "us".into());
        let keymap = crate::keymap::build(Some(&layout));
        let keymap_fd = keymap.as_ref().map(|k| k.fd);

        let mut pollfds = [libc::pollfd {
            fd: eis_fd,
            events: libc::POLLIN,
            revents: 0,
        }];
        while !self.stop.load(Ordering::SeqCst) {
            let rc = unsafe {
                libc::poll(
                    pollfds.as_mut_ptr(),
                    1,
                    200, // poll 200ms so stop is responsive
                )
            };
            if rc < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                warn!("poll failed: {}", io::Error::last_os_error());
                break;
            }
            if rc == 0 {
                continue;
            }
            unsafe { eis_dispatch(self.context) };
            loop {
                let event = unsafe { eis_get_event(self.context) };
                if event.is_null() {
                    break;
                }
                self.handle_event(event, &keymap, keymap_fd);
                unsafe { eis_event_unref(event) };
            }
        }
        debug!("EIS dispatch loop ended");
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn handle_event(
        &self,
        event: *mut eis_event,
        keymap: &Option<Keymap>,
        keymap_fd: Option<i32>,
    ) {
        let kind = unsafe { eis_event_get_type(event) };
        match kind {
            // EIS_EVENT_CLIENT_CONNECT
            1 => {
                let client = unsafe { eis_event_get_client(event) };
                let name = unsafe { eis_client_get_name(client) };
                let name = if name.is_null() {
                    "?".to_string()
                } else {
                    unsafe { std::ffi::CStr::from_ptr(name) }
                        .to_string_lossy()
                        .into_owned()
                };
                if self.client_connected.load(Ordering::SeqCst) {
                    warn!("EIS client already connected; ignoring duplicate connect");
                    return;
                }
                info!("EIS client connected: {name}");
                let rc = unsafe { eis_client_connect(client) };
                if rc < 0 {
                    warn!("failed to accept EIS client ({rc})");
                    return;
                }
                self.client_connected.store(true, Ordering::SeqCst);
                // Advertise a seat with pointer+keyboard for this sender.
                let seat_name = CString::new("omarchy-share").unwrap();
                let seat = unsafe { eis_client_new_seat(client, seat_name.as_ptr()) };
                if seat.is_null() {
                    warn!("eis_client_new_seat failed");
                    return;
                }
                let rc = unsafe {
                    eis_seat_configure_capability(seat, EIS_DEVICE_CAP_POINTER);
                    eis_seat_configure_capability(seat, EIS_DEVICE_CAP_POINTER_ABSOLUTE);
                    eis_seat_configure_capability(seat, EIS_DEVICE_CAP_KEYBOARD);
                    eis_seat_configure_capability(seat, EIS_DEVICE_CAP_BUTTON);
                    eis_seat_configure_capability(seat, EIS_DEVICE_CAP_SCROLL);
                    eis_seat_add(seat)
                };
                debug!("seat advertised (rc={rc})");
            }
            // EIS_EVENT_SEAT_BIND
            3 => {
                let seat = unsafe { eis_event_get_seat(event) };
                if seat.is_null() {
                    warn!("seat bind without seat");
                    return;
                }
                let has_ptr =
                    unsafe { eis_event_seat_has_capability(event, EIS_DEVICE_CAP_POINTER) } != 0;
                let has_kbd =
                    unsafe { eis_event_seat_has_capability(event, EIS_DEVICE_CAP_KEYBOARD) } != 0;
                info!("seat bind (pointer={has_ptr}, keyboard={has_kbd})");
                if has_ptr {
                    self.add_pointer(seat);
                }
                if has_kbd {
                    self.add_keyboard(seat, keymap, keymap_fd);
                }
            }
            // EIS_EVENT_DEVICE_START/STOP_EMULATING
            200 => debug!("device start emulating"),
            201 => debug!("device stop emulating"),
            // EIS_EVENT_POINTER_MOTION
            300 => {
                let dx = unsafe { eis_event_pointer_get_dx(event) };
                let dy = unsafe { eis_event_pointer_get_dy(event) };
                self.injector.motion(dx, dy);
            }
            // EIS_EVENT_POINTER_MOTION_ABSOLUTE
            400 => {
                let x = unsafe { eis_event_pointer_get_absolute_x(event) };
                let y = unsafe { eis_event_pointer_get_absolute_y(event) };
                let nx = x / f64::from(ABS_SIZE);
                let ny = y / f64::from(ABS_SIZE);
                self.injector.motion_absolute(nx, ny);
            }
            // EIS_EVENT_BUTTON_BUTTON
            500 => {
                let btn = unsafe { eis_event_button_get_button(event) };
                let pressed = unsafe { eis_event_button_get_is_press(event) } != 0;
                self.injector.button(evdev_button(btn), pressed);
            }
            // EIS_EVENT_SCROLL_DELTA
            600 => {
                let dx = unsafe { eis_event_scroll_get_dx(event) };
                let dy = unsafe { eis_event_scroll_get_dy(event) };
                if dx != 0.0 {
                    self.injector.axis(Axis::Horizontal, dx * 10.0);
                }
                if dy != 0.0 {
                    self.injector.axis(Axis::Vertical, dy * 10.0);
                }
            }
            // EIS_EVENT_SCROLL_STOP
            601 => {
                let sx = unsafe { eis_event_scroll_get_stop_x(event) };
                let sy = unsafe { eis_event_scroll_get_stop_y(event) };
                if sx != 0 {
                    self.injector.axis_stop(Axis::Horizontal);
                }
                if sy != 0 {
                    self.injector.axis_stop(Axis::Vertical);
                }
            }
            // EIS_EVENT_SCROLL_DISCRETE
            603 => {
                let dx = unsafe { eis_event_scroll_get_discrete_dx(event) };
                let dy = unsafe { eis_event_scroll_get_discrete_dy(event) };
                if dx != 0 {
                    self.injector.axis_discrete(Axis::Horizontal, dx);
                }
                if dy != 0 {
                    self.injector.axis_discrete(Axis::Vertical, dy);
                }
            }
            // EIS_EVENT_KEYBOARD_KEY
            700 => {
                let key = unsafe { eis_event_keyboard_get_key(event) };
                let pressed = unsafe { eis_event_keyboard_get_key_is_press(event) } != 0;
                self.injector.key(key, pressed);
            }
            // EIS_EVENT_CLIENT_DISCONNECT
            2 => {
                info!("EIS client disconnected");
            }
            other => {
                debug!("unhandled EIS event type {other}");
            }
        }
    }

    fn add_pointer(&self, seat: *mut eis_seat) {
        let ptr_name = CString::new("omarchy-share pointer").unwrap();
        let ptr = unsafe { eis_seat_new_device(seat) };
        if ptr.is_null() {
            warn!("eis_seat_new_device (pointer) failed");
            return;
        }
        unsafe {
            eis_device_configure_name(ptr, ptr_name.as_ptr());
            eis_device_configure_type(ptr, EIS_DEVICE_TYPE_PHYSICAL);
            eis_device_configure_capability(ptr, EIS_DEVICE_CAP_POINTER);
            eis_device_configure_capability(ptr, EIS_DEVICE_CAP_POINTER_ABSOLUTE);
            eis_device_configure_capability(ptr, EIS_DEVICE_CAP_BUTTON);
            eis_device_configure_capability(ptr, EIS_DEVICE_CAP_SCROLL);
            eis_device_configure_size(ptr, ABS_SIZE, ABS_SIZE);
            eis_device_add(ptr);
            eis_device_resume(ptr);
        }
        info!("pointer device added");
    }

    fn add_keyboard(&self, seat: *mut eis_seat, keymap: &Option<Keymap>, keymap_fd: Option<i32>) {
        let kbd_name = CString::new("omarchy-share keyboard").unwrap();
        let kbd = unsafe { eis_seat_new_device(seat) };
        if kbd.is_null() {
            warn!("eis_seat_new_device (keyboard) failed");
            return;
        }
        unsafe {
            eis_device_configure_name(kbd, kbd_name.as_ptr());
            eis_device_configure_capability(kbd, EIS_DEVICE_CAP_KEYBOARD);
        }
        if let (Some(km), Some(fd)) = (keymap.as_ref(), keymap_fd) {
            let kmp = unsafe { eis_device_new_keymap(kbd, EIS_KEYMAP_XKB, fd, km.size) };
            if kmp.is_null() {
                warn!("eis_device_new_keymap failed");
            } else {
                unsafe { eis_keymap_add(kmp) };
                self.injector.send_keymap(fd, km.size as u32);
                info!("keymap set ({} bytes)", km.size);
            }
        }
        unsafe {
            eis_device_add(kbd);
            eis_device_resume(kbd);
        }
        info!("keyboard device added");
    }
}

impl Drop for EisHost {
    fn drop(&mut self) {
        unsafe { eis_unref(self.context) };
        debug!("EIS host dropped");
    }
}