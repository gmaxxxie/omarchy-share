//! Contains raw FFI bindings to libeis (the server half of libei).
//!
//! Only the subset needed by this project is bound. Every pointer returned
//! is owned by libeis; we never free memory ourselves except through the
//! `unref` functions declared here.

#![allow(non_camel_case_types, dead_code)]

use libc::{c_char, c_int, size_t, uint32_t};

pub type eis = libc::c_void;
pub type eis_client = libc::c_void;
pub type eis_seat = libc::c_void;
pub type eis_device = libc::c_void;
pub type eis_event = libc::c_void;
pub type eis_keymap = libc::c_void;
pub type eis_region = libc::c_void;

pub const EIS_DEVICE_CAP_POINTER: uint32_t = 1 << 0;
pub const EIS_DEVICE_CAP_POINTER_ABSOLUTE: uint32_t = 1 << 1;
pub const EIS_DEVICE_CAP_KEYBOARD: uint32_t = 1 << 2;
pub const EIS_DEVICE_CAP_SCROLL: uint32_t = 1 << 4;
pub const EIS_DEVICE_CAP_BUTTON: uint32_t = 1 << 5;

pub const EIS_KEYMAP_XKB: c_int = 1;
pub const EIS_DEVICE_TYPE_VIRTUAL: c_int = 1;
pub const EIS_DEVICE_TYPE_PHYSICAL: c_int = 2;

#[repr(C)]
pub enum eis_event_type {
    EIS_EVENT_CLIENT_CONNECT = 1,
    EIS_EVENT_CLIENT_DISCONNECT = 2,
    EIS_EVENT_SEAT_BIND = 3,
    EIS_EVENT_DEVICE_CLOSED = 4,
    EIS_EVENT_DEVICE_READY = 5,
    EIS_EVENT_SEAT_DEVICE_REQUESTED = 6,
    EIS_EVENT_PONG = 90,
    EIS_EVENT_SYNC = 91,
    EIS_EVENT_FRAME = 100,
    EIS_EVENT_DEVICE_START_EMULATING = 200,
    EIS_EVENT_DEVICE_STOP_EMULATING = 201,
    EIS_EVENT_POINTER_MOTION = 300,
    EIS_EVENT_POINTER_MOTION_ABSOLUTE = 400,
    EIS_EVENT_BUTTON_BUTTON = 500,
    EIS_EVENT_SCROLL_DELTA = 600,
    EIS_EVENT_SCROLL_STOP = 601,
    EIS_EVENT_SCROLL_CANCEL = 602,
    EIS_EVENT_SCROLL_DISCRETE = 603,
    EIS_EVENT_KEYBOARD_KEY = 700,
    EIS_EVENT_TOUCH_DOWN = 800,
    EIS_EVENT_TOUCH_UP = 801,
    EIS_EVENT_TOUCH_MOTION = 802,
    EIS_EVENT_TEXT_KEYSYM = 900,
    EIS_EVENT_TEXT_UTF8 = 901,
}

#[link(name = "eis")]
extern "C" {
    pub fn eis_new(user_data: *mut libc::c_void) -> *mut eis;
    pub fn eis_setup_backend_fd(eis: *mut eis) -> c_int;
    pub fn eis_backend_fd_add_client(eis: *mut eis) -> c_int;
    pub fn eis_get_fd(eis: *mut eis) -> c_int;
    pub fn eis_dispatch(eis: *mut eis) -> c_int;
    pub fn eis_get_event(eis: *mut eis) -> *mut eis_event;
    pub fn eis_unref(eis: *mut eis);
    pub fn eis_log_set_priority(eis: *mut eis, priority: c_int);
    pub fn eis_event_type_to_string(kind: i32) -> *const c_char;

    pub fn eis_event_get_type(event: *mut eis_event) -> i32;
    pub fn eis_event_unref(event: *mut eis_event);
    pub fn eis_event_get_client(event: *mut eis_event) -> *mut eis_client;
    pub fn eis_event_get_seat(event: *mut eis_event) -> *mut eis_seat;
    pub fn eis_event_get_device(event: *mut eis_event) -> *mut eis_device;
    pub fn eis_event_get_time(event: *mut eis_event) -> u64;
    pub fn eis_event_seat_has_capability(event: *mut eis_event, cap: uint32_t) -> c_int;

    pub fn eis_client_connect(client: *mut eis_client) -> c_int;
    pub fn eis_client_disconnect(client: *mut eis_client) -> c_int;
    pub fn eis_client_is_sender(client: *mut eis_client) -> c_int;
    pub fn eis_client_get_name(client: *mut eis_client) -> *const c_char;
    pub fn eis_client_new_seat(client: *mut eis_client, name: *const c_char) -> *mut eis_seat;

    pub fn eis_seat_add(seat: *mut eis_seat) -> c_int;
    pub fn eis_seat_configure_capability(seat: *mut eis_seat, cap: uint32_t) -> c_int;
    pub fn eis_seat_remove(seat: *mut eis_seat);
    pub fn eis_seat_new_device(seat: *mut eis_seat) -> *mut eis_device;

    pub fn eis_device_configure_name(device: *mut eis_device, name: *const c_char) -> c_int;
    pub fn eis_device_configure_type(device: *mut eis_device, kind: c_int) -> c_int;
    pub fn eis_device_configure_capability(device: *mut eis_device, cap: uint32_t) -> c_int;
    pub fn eis_device_configure_size(device: *mut eis_device, width: uint32_t, height: uint32_t) -> c_int;
    pub fn eis_device_add(device: *mut eis_device) -> c_int;
    pub fn eis_device_resume(device: *mut eis_device);
    pub fn eis_device_new_keymap(
        device: *mut eis_device,
        kind: c_int,
        fd: c_int,
        size: size_t,
    ) -> *mut eis_keymap;
    pub fn eis_keymap_add(keymap: *mut eis_keymap);

    // pointer / keyboard events (read-only accessors)
    pub fn eis_event_pointer_get_dx(event: *mut eis_event) -> f64;
    pub fn eis_event_pointer_get_dy(event: *mut eis_event) -> f64;
    pub fn eis_event_pointer_get_absolute_x(event: *mut eis_event) -> f64;
    pub fn eis_event_pointer_get_absolute_y(event: *mut eis_event) -> f64;
    pub fn eis_event_button_get_button(event: *mut eis_event) -> uint32_t;
    pub fn eis_event_button_get_is_press(event: *mut eis_event) -> c_int;
    pub fn eis_event_scroll_get_dx(event: *mut eis_event) -> f64;
    pub fn eis_event_scroll_get_dy(event: *mut eis_event) -> f64;
    pub fn eis_event_scroll_get_discrete_dx(event: *mut eis_event) -> c_int;
    pub fn eis_event_scroll_get_discrete_dy(event: *mut eis_event) -> c_int;
    pub fn eis_event_keyboard_get_key(event: *mut eis_event) -> uint32_t;
    pub fn eis_event_keyboard_get_key_is_press(event: *mut eis_event) -> c_int;
    pub fn eis_event_scroll_get_stop_x(event: *mut eis_event) -> c_int;
    pub fn eis_event_scroll_get_stop_y(event: *mut eis_event) -> c_int;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_bitmask_matches_libei() {
        assert_eq!(EIS_DEVICE_CAP_POINTER, 1);
        assert_eq!(EIS_DEVICE_CAP_KEYBOARD, 4);
        assert_eq!(EIS_DEVICE_CAP_BUTTON, 32);
        assert_eq!(EIS_DEVICE_CAP_SCROLL, 16);
    }
}