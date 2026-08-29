#!/usr/bin/env python3
# Omarchy Share — GTK4 management app.
#
# Thin client of the omarchy-shared daemon (JSON over a unix socket).
# Pages: Status, Devices, Pairing, Doctor.

import json
import os
import socket
import subprocess
import sys
import threading

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk

try:
    gi.require_version("Adw", "1")
    from gi.repository import Adw
    HAS_ADW = True
except (ValueError, ImportError):
    HAS_ADW = False


SOCK = os.environ.get(
    "OMARCHY_SHARE_SOCK",
    os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "omarchy-share", "omarchy-share.sock"),
)


def ipc(method, params=None, timeout=6.0):
    """One JSON request against the daemon. Raises on failure."""
    payload = json.dumps({"id": 1, "method": method, "params": params or {}}) + "\n"
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        s.connect(SOCK)
        s.sendall(payload.encode())
        data = s.recv(64 * 1024).decode()
    resp = json.loads(data.splitlines()[0])
    if not resp.get("ok"):
        raise RuntimeError(resp.get("error", "daemon error"))
    return resp.get("result", {})


def daemon_reachable():
    try:
        ipc("status")
        return True
    except Exception:
        return False


def spawn_async(fn, *args, done=None):
    def worker():
        try:
            result = fn(*args)
            if done:
                GLib.idle_add(done, result)
        except Exception as e:  # noqa: BLE001
            if done:
                GLib.idle_add(done, e)

    threading.Thread(target=worker, daemon=True).start()


def set_text(view, text):
    buf = view.get_buffer()
    buf.set_text(text)


class StatusPage(Gtk.Box):
    def __init__(self, app):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        self.app = app
        self.set_margin_top(16)
        self.set_margin_bottom(16)
        self.set_margin_start(24)
        self.set_margin_end(24)

        self.rows = {}

        def row(key, label):
            r = Gtk.ListBoxRow()
            b = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
            l = Gtk.Label(label=label, xalign=0, hexpand=True)
            v = Gtk.Label(label="—", xalign=1, selectable=True)
            b.append(l)
            b.append(v)
            r.set_child(b)
            self.rows[key] = v
            self.listbox.append(r)

        self.listbox = Gtk.ListBox()
        self.listbox.set_selection_mode(Gtk.SelectionMode.NONE)
        row("role", "Role")
        row("identity", "Identity")
        row("engine", "Engine")
        row("portal", "Portal backend")
        row("clipboard_state", "Clipboard (synced bytes)")
        row("discovered", "Discovered computers")
        row("pending", "Pending pairing requests")
        self.append(self.listbox)

        # clipboard toggle
        self.clip_switch = Gtk.Switch()
        clip_row = Gtk.ListBoxRow()
        cb = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        cl = Gtk.Label(label="Enable clipboard sharing", xalign=0, hexpand=True)
        cb.append(cl)
        cb.append(self.clip_switch)
        clip_row.set_child(cb)
        self.listbox.append(clip_row)
        self.clip_switch.connect("notify::active", self.on_clipboard_toggle)

        # role selector
        role_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        role_box.append(Gtk.Label(label="Role", xalign=0, hexpand=True))
        self.role_server = Gtk.ToggleButton(label="Server (has keyboard/mouse)")
        self.role_client = Gtk.ToggleButton(label="Client (controlled)")
        role_box.append(self.role_server)
        role_box.append(self.role_client)
        self.append(role_box)
        self.role_server.connect("toggled", self.on_role_change, "server")
        self.role_client.connect("toggled", self.on_role_change, "client")

        # engine control + refresh
        btn_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        for label, action in (
            ("Start", "start"),
            ("Stop", "stop"),
            ("Restart", "restart"),
        ):
            b = Gtk.Button(label=label)
            b.connect("clicked", lambda _b, a=action: spawn_async(self.do_engine, a, done=self._toastify))
            btn_box.append(b)
        refresh = Gtk.Button(label="Refresh")
        refresh.connect("clicked", lambda _b: self.app.refresh_all())
        btn_box.append(refresh)
        self.append(btn_box)

        self.error = Gtk.Label(label="", wrap=True, xalign=0)
        self.error.add_css_class("error")
        self.append(self.error)

    def do_engine(self, action):
        return "engine " + action + ": " + str(ipc(action, {}, timeout=20).get("started" if action == "start" else ("stopped" if action == "stop" else "restarted")))

    def _toastify(self, msg):
        if isinstance(msg, Exception):
            self.error.set_text("Error: %s" % msg)
        else:
            self.error.set_text("")
            if self.app.toast:
                self.app.toast.add_toast(Adw.Toast(title=str(msg)))

    def on_clipboard_toggle(self, _w, _ps):
        val = self.clip_switch.get_active()
        spawn_async(lambda: ipc("set_clipboard", {"enabled": val}), done=self._toastify)

    def on_role_change(self, widget, role):
        if not widget.get_active():
            return
        spawn_async(lambda: ipc("set_role", {"role": role}, timeout=25), done=self._toastify)

    def update_from_status(self, st):
        self.rows["role"].set_text(st.get("role", "?"))
        self.rows["identity"].set_text(st.get("identity", "?"))
        eng = st.get("engine", {})
        self.rows["engine"].set_text(
            "%s (pid %s)" % (eng.get("status", "?"), eng.get("pid") or "—")
            + (" — " + eng.get("error", "") if eng.get("error") else "")
        )
        self.rows["portal"].set_text(st.get("portal", "—"))
        self.rows["clipboard_state"].set_text(str(st.get("clipboard_state", 0)))
        self.rows["discovered"].set_text(str(st.get("discovered", 0)))
        self.rows["pending"].set_text(str(st.get("pending_pairs", 0)))
        self.clip_switch.handler_block_by_func(self.on_clipboard_toggle)
        self.clip_switch.set_active(bool(st.get("clipboard_enabled", False)))
        self.clip_switch.handler_unblock_by_func(self.on_clipboard_toggle)
        self.role_server.handler_block_by_func(self.on_role_change)
        self.role_client.handler_block_by_func(self.on_role_change)
        if st.get("role") == "server":
            self.role_server.set_active(True)
            self.role_client.set_active(False)
        else:
            self.role_server.set_active(False)
            self.role_client.set_active(True)
        self.role_server.handler_unblock_by_func(self.on_role_change)
        self.role_client.handler_unblock_by_func(self.on_role_change)


class DevicesPage(Gtk.Box):
    def __init__(self, app):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.app = app
        self.set_margin_top(16)
        self.set_margin_bottom(16)
        self.set_margin_start(24)
        self.set_margin_end(24)
        self.listbox = Gtk.ListBox()
        self.listbox.set_selection_mode(Gtk.SelectionMode.NONE)
        self.append(self.listbox)
        b = Gtk.Button(label="Refresh")
        b.connect("clicked", lambda _b: self.app.refresh_devices())
        self.append(b)
        self.error = Gtk.Label(label="", wrap=True, xalign=0)
        self.error.add_css_class("error")
        self.append(self.error)

    def populate(self, devices):
        while (child := self.listbox.get_first_child()) is not None:
            self.listbox.remove(child)
        if not devices:
            row = Gtk.ListBoxRow()
            row.set_child(Gtk.Label(label="No trusted devices yet — pair from the Pairing page", xalign=0))
            self.listbox.append(row)
            return
        for d in devices:
            r = Gtk.ListBoxRow()
            box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            name = Gtk.Label(label="%s\n%s" % (d.get("name", "?"), d.get("id", "")), xalign=0, hexpand=True)
            drop = Gtk.DropDown.new_from_strings(["right", "left", "top", "bottom"])
            drop.set_selected({"right": 0, "left": 1, "top": 2, "bottom": 3}.get(d.get("topology") or "right", 0))
            dev_id = d.get("id")
            drop.connect(
                "notify::selected",
                lambda _w, _p, i=dev_id, dd=drop: spawn_async(
                    lambda: ipc("set_topology", {"id": i, "dir": ["right", "left", "top", "bottom"][dd.get_selected()]}, timeout=20),
                    done=self.app.toastify,
                ),
            )
            remove = Gtk.Button(label="Remove")
            remove.connect("clicked", lambda _b, i=dev_id: spawn_async(lambda: ipc("remove_device", {"id": i}), done=self.app.refresh_devices))
            box.append(name)
            box.append(drop)
            box.append(remove)
            r.set_child(box)
            self.listbox.append(r)


class PairPage(Gtk.Box):
    def __init__(self, app):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.app = app
        self.set_margin_top(16)
        self.set_margin_bottom(16)
        self.set_margin_start(24)
        self.set_margin_end(24)

        self.append(Gtk.Label(label="Discovered computers on the LAN", xalign=0))
        self.servers_box = Gtk.ListBox()
        self.servers_box.set_selection_mode(Gtk.SelectionMode.NONE)
        self.append(self.servers_box)

        self.append(Gtk.Label(label="Pending pairing requests", xalign=0))
        self.pending_box = Gtk.ListBox()
        self.pending_box.set_selection_mode(Gtk.SelectionMode.NONE)
        self.append(self.pending_box)

        b = Gtk.Button(label="Refresh")
        b.connect("clicked", lambda _b: self.app.refresh_pair())
        self.append(b)
        self.error = Gtk.Label(label="", wrap=True, xalign=0)
        self.error.add_css_class("error")
        self.append(self.error)

    def populate(self, services, pending):
        def clear(box):
            while (c := box.get_first_child()) is not None:
                box.remove(c)

        clear(self.servers_box)
        if not services:
            self.servers_box.append(Gtk.ListBoxRow(child=Gtk.Label(label="No Omarchy Share computers discovered yet", xalign=0)))
        for s in services:
            r = Gtk.ListBoxRow()
            box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            label = Gtk.Label(label="%s · %s\n%s" % (s.get("name", "?"), s.get("role", "?"), s.get("addr") or "—"), xalign=0, hexpand=True)
            connect = Gtk.Button(label="Connect")
            connect.connect(
                "clicked",
                lambda _b, n=s.get("name"): spawn_async(lambda: ipc("pair_connect", {"name": n}, timeout=15), done=self.app.toastify),
            )
            box.append(label)
            box.append(connect)
            r.set_child(box)
            self.servers_box.append(r)

        clear(self.pending_box)
        if not pending:
            self.pending_box.append(Gtk.ListBoxRow(child=Gtk.Label(label="No pending requests", xalign=0)))
        for p in pending:
            r = Gtk.ListBoxRow()
            box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            label = Gtk.Label(label="%s · %s\n%s" % (p.get("device_name", "?"), p.get("pair_id"), p.get("addr") or "—"), xalign=0, hexpand=True)
            pid = p.get("pair_id")
            approve = Gtk.Button(label="Approve")
            approve.connect("clicked", lambda _b, i=pid: spawn_async(lambda: ipc("pair_approve", {"pair_id": i}, timeout=20), done=self.app.refresh_pair))
            reject = Gtk.Button(label="Reject")
            reject.connect("clicked", lambda _b, i=pid: spawn_async(lambda: ipc("pair_reject", {"pair_id": i}), done=self.app.refresh_pair))
            box.append(label)
            box.append(approve)
            box.append(reject)
            r.set_child(box)
            self.pending_box.append(r)


class DoctorPage(Gtk.Box):
    def __init__(self, app):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.app = app
        self.set_margin_top(16)
        self.set_margin_bottom(16)
        self.set_margin_start(24)
        self.set_margin_end(24)
        self.view = Gtk.TextView(editable=False, monospace=True, wrap_mode=Gtk.WrapMode.WORD)
        sc = Gtk.ScrolledWindow()
        sc.set_vexpand(True)
        sc.set_child(self.view)
        self.append(sc)
        b = Gtk.Button(label="Run doctor")
        b.connect("clicked", lambda _b: spawn_async(self.run_doctor, done=self._apply))
        self.append(b)

    def run_doctor(self):
        try:
            report = ipc("doctor", timeout=20)
            lines = ["omarchy-share doctor (%s)" % report.get("overall", "?")]
            for c in report.get("checks", []):
                lines.append("%s %s — %s" % ({"ok": "✓", "warn": "⚠", "fail": "✗", "info": "·"}.get(c.get("status"), "?"), c.get("name"), c.get("message")))
            return "\n".join(lines)
        except Exception as e:  # noqa: BLE001
            return "doctor failed: %s" % e

    def _apply(self, text):
        set_text(self.view, text if isinstance(text, str) else str(text))


class ShareApp(Adw.Application if HAS_ADW else Gtk.Application):
    def __init__(self):
        super().__init__(application_id="io.omarchy.share")
        self.win = None
        self.toast = None
        self.status_page = None
        self.devices_page = None
        self.pair_page = None
        self.doctor_page = None

    def do_activate(self):
        if self.win:
            self.win.present()
            return
        if HAS_ADW:
            win = Adw.ApplicationWindow(application=self)
            hb = Adw.HeaderBar()
            vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
            vbox.append(hb)
        else:
            win = Gtk.ApplicationWindow(application=self)
            vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
            vbox.append(Gtk.HeaderBar(title="Omarchy Share"))

        stack = Gtk.Stack()
        self.stack = stack
        self.status_page = StatusPage(self)
        self.devices_page = DevicesPage(self)
        self.pair_page = PairPage(self)
        self.doctor_page = DoctorPage(self)
        stack.add_titled(self.status_page, "status", "Status")
        stack.add_titled(self.devices_page, "devices", "Devices")
        stack.add_titled(self.pair_page, "pair", "Pairing")
        stack.add_titled(self.doctor_page, "doctor", "Doctor")

        sidebar = Gtk.StackSidebar()
        sidebar.set_stack(stack)
        main = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL)
        main.append(sidebar)
        main.append(stack)
        vbox.append(main)

        if HAS_ADW:
            self.toast = Adw.ToastOverlay()
            self.toast.set_child(vbox)
            win.set_content(self.toast)
        else:
            win.set_child(vbox)

        win.set_default_size(780, 520)
        win.set_title("Omarchy Share")
        self.win = win
        win.present()

        self.refresh_all()
        GLib.timeout_add_seconds(3, self.refresh_all)

    def toastify(self, msg):
        if isinstance(msg, Exception):
            if self.win:
                self.win.set_title("Omarchy Share — error")
            return
        if self.toast:
            self.toast.add_toast(Adw.Toast(title=str(msg)))

    def refresh_all(self):
        try:
            st = ipc("status")
            self.status_page.update_from_status(st)
            self.refresh_devices()
            self.refresh_pair()
        except Exception:
            self.status_page.rows["engine"].set_text("daemon unreachable")
        return True

    def refresh_devices(self):
        try:
            cfg = ipc("get_config")
            self.devices_page.populate(cfg.get("trusted_devices", []))
            self.devices_page.error.set_text("")
        except Exception as e:  # noqa: BLE001
            self.devices_page.error.set_text("daemon unreachable: %s" % e)

    def refresh_pair(self):
        try:
            services = ipc("browse_list").get("services", [])
            pending = ipc("pair_list").get("pending", [])
            self.pair_page.populate(services, pending)
        except Exception as e:  # noqa: BLE001
            self.pair_page.error.set_text("daemon unreachable: %s" % e)


def main():
    if HAS_ADW:
        app = ShareApp()
        app.run(sys.argv)
    else:
        app = ShareApp()
        app.run(sys.argv)


if __name__ == "__main__":
    main()