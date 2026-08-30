//! `omarchy-share doctor` — environment/health diagnostics.
//!
//! Checks run locally (no daemon required) and are also served through the
//! daemon so a running engine contributes live state. Output is friendly for
//! humans and machine-readable for `--json`.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{Config, Role};
use crate::deskflow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
    Info,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub status: CheckStatus,
    pub message: String,
}

impl Check {
    fn new(name: impl Into<String>, status: CheckStatus, message: impl Into<String>) -> Self {
        Check {
            name: name.into(),
            status,
            message: message.into(),
        }
    }
    fn ok(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Ok, message)
    }
    fn warn(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Warn, message)
    }
    fn fail(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Fail, message)
    }
    fn info(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Info, message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Overall {
    Ready,
    Degraded,
    Blocked,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DoctorReport {
    pub checks: Vec<Check>,
    pub overall: Overall,
}

impl DoctorReport {
    pub fn compute_overall(checks: &[Check]) -> Overall {
        if checks.iter().any(|c| c.status == CheckStatus::Fail) {
            Overall::Blocked
        } else if checks.iter().any(|c| c.status == CheckStatus::Warn) {
            Overall::Degraded
        } else {
            // Info items are informational only (e.g. "clipboard enabled",
            // "engine running") and must not keep a healthy box at DEGRADED.
            Overall::Ready
        }
    }
}

/// Collects all checks for the given role (defaults to the on-disk config role).
pub fn run(config: Option<&Config>, engine_json: Option<&str>) -> DoctorReport {
    let mut checks = Vec::new();

    // --- platform ---------------------------------------------------------
    checks.push(check_os_release());
    checks.push(check_hyprland());
    checks.push(check_wayland());

    // --- deskflow engine --------------------------------------------------
    let bin = deskflow::detect_binary();
    match &bin {
        Ok(b) => {
            checks.push(Check::ok("deskflow-installed", b.display().to_string()));
            let v = deskflow::detect_version(b);
            checks.push(if v == "unknown" {
                Check::warn("deskflow-version", format!("present, version unreadable ({b:?})"))
            } else {
                Check::ok("deskflow-version", format!("Deskflow {v}"))
            });
        }
        Err(e) => {
            checks.push(Check::fail(
                "deskflow-installed",
                format!("{e} (install with: sudo pacman -S deskflow)"),
            ));
        }
    }

    // --- network ----------------------------------------------------------
    let lan = lan_interface();
    let (face, ip) = match &lan {
        Some((f, i)) => (f.clone(), i.clone()),
        None => (String::new(), String::new()),
    };
    if let Some((f, i)) = &lan {
        checks.push(Check::ok("lan-interface", f.clone()));
        checks.push(Check::ok("lan-address", i.clone()));
    } else {
        checks.push(Check::fail("lan-interface", "no active LAN interface found"));
        checks.push(Check::fail("lan-address", "no IPv4 address found"));
    }

    let avahi = check_avahi();
    let avahi_active = avahi.status == CheckStatus::Ok || avahi.status == CheckStatus::Info;
    checks.push(avahi);

    // --- ports ------------------------------------------------------------
    let cfg = config.cloned().unwrap_or_else(|| Config::load_or_create().unwrap_or_default());
    checks.push(check_port_free(
        "port-ctrl",
        cfg.service.ctrl_port,
        "control channel",
        None,
        engine_json.is_some(),
    ));
    checks.push(check_port_free(
        "port-deskflow",
        cfg.deskflow.port,
        "deskflow engine",
        engine_running(engine_json),
        engine_json.is_some(),
    ));

    // --- firewall ---------------------------------------------------------
    checks.push(check_firewall(&cfg, &ip));

    // --- portal support ---------------------------------------------------
    match cfg.role {
        Role::Server => {
            if hyprland_portal_has_input_capture() {
                checks.push(Check::ok(
                    "portal-input-capture",
                    "Hyprland portal provides InputCapture (server OK)",
                ));
            } else {
                checks.push(Check::fail(
                    "portal-input-capture",
                    "xdg-desktop-portal-hyprland lacks InputCapture; deskflow server won't work",
                ));
            }
        }
        Role::Client => {
            let p = portal_backend_file();
            if p.is_some() {
                let owned = portal_backend_running();
                let msg = if owned {
                    "omarchy-share portal backend present and running"
                } else {
                    "omarchy-share portal backend present but D-Bus name not owned (is the daemon running?)"
                };
                checks.push(Check::ok("portal-remote-desktop", msg));
            } else {
                checks.push(Check::warn(
                    "portal-remote-desktop",
                    "omarchy-share RemoteDesktop portal backend not installed (client injection needs it)",
                ));
            }
        }
    }

    // --- clipboard --------------------------------------------------------
    let (wl_copy, wl_paste) = (has_bin("wl-copy"), has_bin("wl-paste"));
    if wl_copy && wl_paste {
        checks.push(Check::ok("clipboard-tools", "wl-copy/wl-paste available"));
    } else {
        checks.push(Check::fail(
            "clipboard-tools",
            "wl-clipboard missing (install: sudo pacman -S wl-clipboard)",
        ));
    }

    // --- configuration ----------------------------------------------------
    match Config::load() {
        Ok(c) => {
            checks.push(Check::ok("configuration", format!("valid; role={}", c.role_label())));
            checks.push(Check::info(
                "clipboard",
                if c.clipboard.enabled {
                    "clipboard sharing enabled"
                } else {
                    "clipboard sharing disabled"
                },
            ));
        }
        Err(e) => checks.push(Check::fail("configuration", format!("{e}"))),
    }

    // --- engine/service state ---------------------------------------------
    match engine_json {
        Some(j) => checks.push(Check::info("engine", j.to_string())),
        None => checks.push(Check::info("engine", "daemon not queried (no engine state)")),
    }

    let overall = DoctorReport::compute_overall(&checks);
    let _ = (avahi_active, face);
    DoctorReport { checks, overall }
}

fn check_os_release() -> Check {
    let id = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("ID="))
                .map(|l| l.trim_start_matches("ID=").trim_matches('"').to_string())
        });
    match id.as_deref() {
        Some("omarchy") => Check::ok("omarchy", "Omarchy detected"),
        Some(other) => Check::warn("omarchy", format!("OS is {other}, not Omarchy (may still work)")),
        None => Check::warn("omarchy", "cannot read /etc/os-release"),
    }
}

fn check_hyprland() -> Check {
    if has_bin("hyprctl") {
        Check::ok("hyprland", "hyprctl available")
    } else if hyprland_running() {
        Check::ok("hyprland", "Hyprland session detected")
    } else {
        Check::warn("hyprland", "Hyprland not detected")
    }
}

fn check_wayland() -> Check {
    let wl = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let st = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    if !wl.is_empty() || st.eq_ignore_ascii_case("wayland") {
        Check::ok("wayland", "Wayland session detected")
    } else {
        Check::warn("wayland", "not running under Wayland")
    }
}

fn check_avahi() -> Check {
    if !has_bin("avahi-publish") || !has_bin("avahi-browse") {
        return Check::fail("avahi", "avahi-tools missing (install: sudo pacman -S avahi)");
    }
    // avahi-daemon active? (system service)
    let out = run_cmd(&["systemctl", "is-active", "avahi-daemon"]);
    match out.as_deref() {
        Some("active") | Some("activating") => Check::ok("avahi", "avahi-daemon active"),
        Some(s) => Check::warn("avahi", format!("avahi-daemon {s}; discovery may not work")),
        None => Check::warn("avahi", "cannot query avahi-daemon status"),
    }
}

fn check_port_free(
    name: &str,
    port: u16,
    what: &str,
    engine_running: Option<bool>,
    daemon_running: bool,
) -> Check {
    if engine_running == Some(true) && name == "port-deskflow" {
        return Check::info(name, format!("deskflow {port}: engine running (port in use by design)"));
    }
    if daemon_running && name == "port-ctrl" {
        // Our own daemon holds the control listener — a bind test would be a false positive.
        return Check::ok(name, format!("{what} {port}: held by the running daemon (OK)"));
    }
    match TcpListener::bind(("0.0.0.0", port)) {
        Ok(_) => Check::ok(name, format!("{what} port {port} free")),
        Err(e) => Check::warn(name, format!("{what} port {port}: {e}")),
    }
}

/// ufw default input policy + whether our ports are allowed for private LANs.
fn check_firewall(cfg: &Config, lan_ip: &str) -> Check {
    let default_drop = std::fs::read_to_string("/etc/default/ufw")
        .ok()
        .map(|s| s.lines().any(|l| l.starts_with("DEFAULT_INPUT_POLICY=\"DROP\"")))
        .unwrap_or(false);
    let rules = std::fs::read_to_string("/etc/ufw/user.rules").unwrap_or_default();
    let ctrl_allowed = rules.contains(&cfg.service.ctrl_port.to_string());
    let engine_allowed = rules.contains(&cfg.deskflow.port.to_string());
    if !default_drop {
        Check::info(
            "firewall",
            "ufw inactive or default-allow; no action needed",
        )
    } else if ctrl_allowed && engine_allowed {
        Check::ok(
            "firewall",
            format!("ufw allows ports {}/{},{} for LAN ({lan_ip})",
                cfg.deskflow.port, "ctrl", cfg.service.ctrl_port),
        )
    } else {
        Check::warn(
            "firewall",
            format!(
                "ufw default-DROP; ports not yet allowed. Run: omarchy-share firewall --allow-lan (sudo)"
            ),
        )
    }
}

fn hyprland_running() -> bool {
    run_cmd(&["hyprctl", "monitors"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Hyprland portal advertises InputCapture?
fn hyprland_portal_has_input_capture() -> bool {
    for p in ["/usr/share/xdg-desktop-portal/portals/hyprland.portal",
              "/usr/local/share/xdg-desktop-portal/portals/hyprland.portal"] {
        if let Ok(s) = std::fs::read_to_string(p) {
            return s.contains("InputCapture");
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let user = format!("{home}/.local/share/xdg-desktop-portal/portals/hyprland.portal");
    std::fs::read_to_string(user)
        .map(|s| s.contains("InputCapture"))
        .unwrap_or(false)
}

/// Our own RemoteDesktop portal backend file (user-level).
fn portal_backend_file() -> Option<PathBuf> {
    let dirs = [
        std::env::var("HOME")
            .map(|h| PathBuf::from(h).join(".local/share/xdg-desktop-portal/portals"))
            .unwrap_or_default(),
    ];
    let _ = dirs; // keep simple: single user dir
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = Path::new(&home).join(".local/share/xdg-desktop-portal/portals");
    for name in ["omarchy-share.portal", "omarchy-share-remote.portal"] {
        let p = dir.join(name);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Is our portal backend's D-Bus name currently owned by a process?
fn portal_backend_running() -> bool {
    run_cmd(&[
        "busctl",
        "--user",
        "--no-pager",
        "call",
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        "s",
        "org.freedesktop.impl.portal.desktop.omarchy-share",
    ])
    .map(|s| s.contains("true"))
    .unwrap_or(false)
}

fn engine_running(engine_json: Option<&str>) -> Option<bool> {
    let value = serde_json::from_str::<serde_json::Value>(engine_json?).ok()?;
    Some(value.get("status").and_then(|s| s.as_str()) == Some("running"))
}

pub fn lan_interface() -> Option<(String, String)> {
    // Default route interface.
    let route = run_cmd(&["ip", "-4", "route", "show", "default"])?;
    let mut iface = None;
    for l in route.lines() {
        let mut words = l.split_whitespace();
        while let Some(w) = words.next() {
            if w == "dev" {
                iface = words.next().map(String::from);
                break;
            }
        }
        if iface.is_some() {
            break;
        }
    }
    let iface = iface?;
    // IPv4 address of that interface (parseable, excludes tailscale/loopback).
    let addrs = run_cmd(&["ip", "-4", "-o", "addr", "show", "dev", &iface])?;
    for l in addrs.lines() {
        let fields: Vec<&str> = l.split_whitespace().collect();
        // fields: [idx, iface, inet, ip/prefix, ...]
        if fields.len() >= 4 && fields[2] == "inet" {
            let ip = fields[3].split('/').next().unwrap_or_default().to_string();
            if !ip.is_empty() && ip != "127.0.0.1" {
                return Some((iface.clone(), ip));
            }
        }
    }
    None
}

fn has_bin(name: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| !d.is_empty() && Path::new(d).join(name).is_file())
}

/// Run a short command with a timeout; return trimmed stdout (None on error).
fn run_cmd(args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(args[0]);
    cmd.args(&args[1..]).stdout(Stdio::piped()).stderr(Stdio::null());
    deskflow::run_checked(cmd, Duration::from_secs(5)).ok().flatten()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overall_classification() {
        let ok = |s: CheckStatus| Check::new("x", s, "m");
        assert_eq!(
            DoctorReport::compute_overall(&[ok(CheckStatus::Ok)]),
            Overall::Ready
        );
        assert_eq!(
            DoctorReport::compute_overall(&[ok(CheckStatus::Ok), ok(CheckStatus::Warn)]),
            Overall::Degraded
        );
        assert_eq!(
            DoctorReport::compute_overall(&[ok(CheckStatus::Ok), ok(CheckStatus::Fail)]),
            Overall::Blocked
        );
        // Info items are informational and must not degrade an otherwise
        // healthy box (clipboard enabled / engine running are always present).
        assert_eq!(
            DoctorReport::compute_overall(&[ok(CheckStatus::Info)]),
            Overall::Ready
        );
    }

    #[test]
    fn lan_parser_on_sample_output() {
        // route line from `ip -4 route show default`
        let route = "default via 192.168.1.1 dev wlp2s0 proto dhcp src 192.168.1.20 metric 600";
        let mut iface = None;
        let mut words = route.split_whitespace();
        while let Some(w) = words.next() {
            if w == "dev" {
                iface = words.next().map(String::from);
                break;
            }
        }
        assert_eq!(iface.as_deref(), Some("wlp2s0"));
        // addr line from `ip -4 -o addr show dev wlp2s0`
        let addr = "3: wlp2s0    inet 192.168.1.20/24 brd 192.168.1.255 scope global dynamic noprefixroute wlp2s0";
        let fields: Vec<&str> = addr.split_whitespace().collect();
        assert_eq!(fields[2], "inet");
        assert_eq!(fields[3].split('/').next(), Some("192.168.1.20"));
    }

    #[test]
    fn portal_capture_detection_alive() {
        // Does not assert the result, just that it doesn't panic on this box.
        let _ = hyprland_portal_has_input_capture();
    }
}