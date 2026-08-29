//! `omarchy-share` — command line interface.
//!
//! Talks to the daemon over the unix socket when possible; `doctor` and local
//! config operations work without a daemon.

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;

use omarchy_share::config::{Config, Role};
use omarchy_share::doctor;
use omarchy_share::ipc;
use omarchy_share::{paths, VERSION};

const IPC_TIMEOUT: Duration = Duration::from_secs(5);
const DAEMON_NAME: &str = "omarchy-shared";

#[derive(Parser)]
#[command(
    name = "omarchy-share",
    about = "Omarchy Share — LAN keyboard/mouse sharing control plane",
    version = VERSION
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show daemon + engine status
    Status,
    /// Start the daemon (and with it the sharing engine)
    Start,
    /// Stop the daemon and engine
    Stop,
    /// Restart the engine (keeps daemon running)
    Restart,
    /// Run environment diagnostics
    Doctor {
        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Set this computer's role
    #[command(name = "set-role")]
    SetRole { role: RoleArg },
    /// Enable/disable clipboard sharing
    #[command(name = "set-clipboard")]
    SetClipboard { enabled: bool },
    /// Manage trusted devices
    Devices {
        #[command(subcommand)]
        action: DevicesAction,
    },
    /// Pair with a discovered server (connect / approve / reject / list)
    Pair {
        #[command(subcommand)]
        action: PairAction,
    },
    /// List computers discovered on the LAN
    Browse,
    /// Firewall helper for LAN-scoped port rules
    Firewall {
        #[command(subcommand)]
        action: FirewallAction,
    },
    /// Show recent engine logs
    Logs {
        /// Number of lines
        #[arg(long, default_value_t = 50)]
        lines: usize,
    },
}

#[derive(Subcommand)]
enum DevicesAction {
    /// List trusted devices
    List,
    /// Remove a trusted device by id
    #[command(name = "remove")]
    Remove { id: String },
    /// Set the screen position of a trusted device (server role): left|right|top|bottom
    #[command(name = "set-topology")]
    SetTopology { id: String, dir: String },
}

#[derive(Subcommand)]
enum PairAction {
    /// List pending pairing requests and trusted devices
    List,
    /// Connect to a discovered server by name (or id) and start pairing
    Connect {
        name: String,
    },
    /// Approve a pending pairing request (server side)
    Approve { pair_id: String },
    /// Reject a pending pairing request (server side)
    Reject { pair_id: String },
}

#[derive(Subcommand)]
enum FirewallAction {
    /// Print (or apply with --apply) ufw rules allowing LAN peers
    AllowLan {
        /// Actually run the ufw commands (requires sudo)
        #[arg(long)]
        apply: bool,
    },
    /// Show the current rule status
    Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum RoleArg {
    Server,
    Client,
}

impl From<RoleArg> for Role {
    fn from(r: RoleArg) -> Self {
        match r {
            RoleArg::Server => Role::Server,
            RoleArg::Client => Role::Client,
        }
    }
}

fn main() {
    let cli = Cli::parse();
    let code = match run(cli) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn run(cli: Cli) -> omarchy_share::Result<()> {
    match cli.cmd {
        Cmd::Status => cmd_status(),
        Cmd::Start => cmd_start(),
        Cmd::Stop => cmd_stop(),
        Cmd::Restart => cmd_restart(),
        Cmd::Doctor { json } => cmd_doctor(json),
        Cmd::SetRole { role } => cmd_set_role(role.into()),
        Cmd::SetClipboard { enabled } => cmd_set_clipboard(enabled),
        Cmd::Devices { action } => cmd_devices(action),
        Cmd::Pair { action } => cmd_pair(action),
        Cmd::Browse => cmd_browse(),
        Cmd::Firewall { action } => cmd_firewall(action),
        Cmd::Logs { lines } => cmd_logs(lines),
    }
}

fn daemon_reachable() -> bool {
    ipc::request("status", json!({}), IPC_TIMEOUT).is_ok()
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

fn cmd_status() -> omarchy_share::Result<()> {
    match ipc::request("status", json!({}), IPC_TIMEOUT) {
        Ok(v) => {
            println!("Omarchy Share {}", VERSION);
            println!("Status: running");
            println!("Role: {}", v["role"].as_str().unwrap_or("?"));
            println!("Identity: {}", v["identity"].as_str().unwrap_or("?"));
            println!(
                "Clipboard: {}",
                if v["clipboard_enabled"].as_bool().unwrap_or(false) {
                    "enabled"
                } else {
                    "disabled"
                }
            );
            let eng = &v["engine"];
            println!(
                "Engine: {}",
                eng["status"].as_str().unwrap_or("?")
            );
            if let Some(pid) = eng["pid"].as_u64() {
                println!("Engine pid: {pid}");
            }
            if let Some(e) = eng["error"].as_str() {
                println!("Engine error: {e}");
            }
            Ok(())
        }
        Err(e) => {
            println!("Omarchy Share {}", VERSION);
            println!("Status: stopped (daemon not running)");
            println!("  {e}");
            println!("Start with: omarchy-share start");
            Ok(())
        }
    }
}

fn cmd_start() -> omarchy_share::Result<()> {
    if daemon_reachable() {
        ensure_engine();
        return Ok(());
    }
    if systemd_unit_enabled() {
        println!("starting via systemd (user unit)…");
        let out = Command::new("systemctl")
            .args(["--user", "start", "omarchy-share"])
            .status();
        match out {
            Ok(s) if s.success() => {
                wait_for_daemon();
                ensure_engine();
                return Ok(());
            }
            Ok(s) => {
                eprintln!("systemctl start failed ({s}); falling back to manual start");
            }
            Err(e) => eprintln!("systemctl unavailable ({e}); falling back to manual start"),
        }
    }
    start_daemon_manual()?;
    wait_for_daemon();
    ensure_engine();
    Ok(())
}

/// Make sure the sharing engine is running (idempotent).
fn ensure_engine() {
    match ipc::request("start", json!({}), IPC_TIMEOUT) {
        Ok(_) => println!("sharing started"),
        Err(e) => println!("engine start deferred: {e}"),
    }
}

fn cmd_stop() -> omarchy_share::Result<()> {
    if daemon_reachable() {
        ipc::request("stop", json!({}), IPC_TIMEOUT)?;
        println!("stopped");
        return Ok(());
    }
    if let Some(pid) = read_pid_file() {
        // best-effort: signal the daemon
        let _ = Command::new("kill").arg(pid.to_string()).status();
        let _ = std::fs::remove_file(paths::pid_file());
        println!("stopped (signalled pid {pid})");
        return Ok(());
    }
    println!("daemon not running");
    Ok(())
}

fn cmd_restart() -> omarchy_share::Result<()> {
    if daemon_reachable() {
        ipc::request("restart", json!({}), IPC_TIMEOUT)?;
        println!("engine restarted");
        return Ok(());
    }
    println!("daemon not running; nothing to restart (start it with: omarchy-share start)");
    Ok(())
}

fn cmd_doctor(json: bool) -> omarchy_share::Result<()> {
    let engine_json = daemon_reachable()
        .then(|| {
            ipc::request("status", json!({}), IPC_TIMEOUT)
                .ok()
                .and_then(|v| v.get("engine").cloned())
                .map(|v| v.to_string())
        })
        .flatten();
    let report = doctor::run(None, engine_json.as_deref());
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    for c in &report.checks {
        let icon = match c.status {
            doctor::CheckStatus::Ok => "✓",
            doctor::CheckStatus::Warn => "⚠",
            doctor::CheckStatus::Fail => "✗",
            doctor::CheckStatus::Info => "·",
        };
        println!("{icon} {} — {}", c.name, c.message);
    }
    let overall = match report.overall {
        doctor::Overall::Ready => "READY",
        doctor::Overall::Degraded => "DEGRADED",
        doctor::Overall::Blocked => "BLOCKED",
    };
    println!("\nOverall: {overall}");
    Ok(())
}

fn cmd_set_role(role: Role) -> omarchy_share::Result<()> {
    if daemon_reachable() {
        let v = ipc::request("set_role", json!({ "role": match role { Role::Server => "server", Role::Client => "client" } }), IPC_TIMEOUT)?;
        println!("role updated to {}", v["role"].as_str().unwrap_or("?"));
        return Ok(());
    }
    // daemon offline: change the file directly (role applies at next start)
    let mut cfg = Config::load_or_create()?;
    let prev = cfg.set_role(role)?;
    println!(
        "role updated to {} (was {}) — will apply when the daemon starts",
        cfg.role_label(),
        match prev {
            Role::Server => "server",
            Role::Client => "client",
        }
    );
    Ok(())
}

fn cmd_set_clipboard(enabled: bool) -> omarchy_share::Result<()> {
    if daemon_reachable() {
        ipc::request("set_clipboard", json!({ "enabled": enabled }), IPC_TIMEOUT)?;
    } else {
        let mut cfg = Config::load_or_create()?;
        cfg.clipboard.enabled = enabled;
        cfg.save()?;
    }
    println!(
        "clipboard sharing {}",
        if enabled { "enabled" } else { "disabled" }
    );
    Ok(())
}

fn cmd_browse() -> omarchy_share::Result<()> {
    let v = ipc::request("browse_list", json!({}), IPC_TIMEOUT)?;
    let services = v["services"].as_array().cloned().unwrap_or_default();
    if services.is_empty() {
        println!("no Omarchy Share computers discovered on the LAN yet");
        println!("(is the other machine's daemon running? try again in a few seconds)");
        return Ok(());
    }
    for s in services {
        let name = s["name"].as_str().unwrap_or("?");
        let role = s["role"].as_str().unwrap_or("?");
        let addr = s["addr"].as_str().unwrap_or("—");
        let id = s["id"].as_str().unwrap_or("");
        println!("{name}\t{role}\t{addr}\t{id}");
    }
    Ok(())
}

fn cmd_pair(action: PairAction) -> omarchy_share::Result<()> {
    match action {
        PairAction::List => {
            let v = ipc::request("pair_list", json!({}), IPC_TIMEOUT)?;
            let trusted = v["trusted_count"].as_u64().unwrap_or(0);
            let pending = v["pending"].as_array().cloned().unwrap_or_default();
            if pending.is_empty() {
                println!("no pending pairing requests");
            } else {
                println!("pending pairing requests:");
                for p in &pending {
                    let pid = p["pair_id"].as_str().unwrap_or("?");
                    let name = p["device_name"].as_str().unwrap_or("?");
                    let addr = p["addr"].as_str().unwrap_or("?");
                    println!("  {pid}\t{name}\t{addr}");
                }
                println!("  → approve: omarchy-share pair approve <pair_id>");
            }
            println!("trusted devices: {trusted}");
            Ok(())
        }
        PairAction::Connect { name } => {
            let v = ipc::request("pair_connect", json!({ "name": name }), IPC_TIMEOUT)?;
            println!(
                "connecting to {} — if the server has never seen this device, \
                 it must approve: run 'omarchy-share pair list' + 'pair approve <pair_id>' on the server",
                name
            );
            println!("  ({})", v["addr"].as_str().unwrap_or("?"));
            Ok(())
        }
        PairAction::Approve { pair_id } => {
            let v = ipc::request("pair_approve", json!({ "pair_id": pair_id }), IPC_TIMEOUT)?;
            println!("approved: {}", v["device"].as_str().unwrap_or("?"));
            Ok(())
        }
        PairAction::Reject { pair_id } => {
            ipc::request("pair_reject", json!({ "pair_id": pair_id }), IPC_TIMEOUT)?;
            println!("rejected {pair_id}");
            Ok(())
        }
    }
}

fn cmd_devices(action: DevicesAction) -> omarchy_share::Result<()> {
    match action {
        DevicesAction::List => {
            let cfg = if daemon_reachable() {
                let v = ipc::request("get_config", json!({}), IPC_TIMEOUT)?;
                v
            } else {
                let cfg = Config::load_or_create()?;
                serde_json::to_value(&cfg)?
            };
            let list = cfg["trusted_devices"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                println!("no trusted devices");
            }
            for d in list {
                let id = d["id"].as_str().unwrap_or("?");
                let name = d["name"].as_str().unwrap_or("?");
                let top = d["topology"].as_str().unwrap_or("right");
                println!("{id}\t{name}\t{top}");
            }
            Ok(())
        }
        DevicesAction::Remove { id } => {
            if daemon_reachable() {
                ipc::request("remove_device", json!({ "id": id }), IPC_TIMEOUT)?;
            } else {
                let mut cfg = Config::load_or_create()?;
                if cfg.remove_trusted(&id)? {
                    cfg.save()?;
                }
            }
            println!("device {id} removed");
            Ok(())
        }
        DevicesAction::SetTopology { id, dir } => {
            if daemon_reachable() {
                let v = ipc::request("set_topology", json!({ "id": id, "dir": dir }), IPC_TIMEOUT)?;
                println!("topology updated: {}", v["device"].as_str().unwrap_or("?"));
            } else {
                // local fallback (applies on next engine start)
                let mut cfg = Config::load_or_create()?;
                let top = match dir.as_str() {
                    "left" => omarchy_share::Topology::Left,
                    "right" => omarchy_share::Topology::Right,
                    "top" => omarchy_share::Topology::Top,
                    "bottom" => omarchy_share::Topology::Bottom,
                    _ => return Err(omarchy_share::Error::Config("dir must be left|right|top|bottom".into())),
                };
                let found = cfg
                    .trusted_devices
                    .iter_mut()
                    .find(|d| d.id == id)
                    .map(|d| {
                        d.topology = Some(top);
                    })
                    .is_some();
                if !found {
                    return Err(omarchy_share::Error::NotFound(format!("device {id}")));
                }
                cfg.save()?;
                println!("topology updated (applies on next engine start)");
            }
            Ok(())
        }
    }
}

fn cmd_firewall(action: FirewallAction) -> omarchy_share::Result<()> {
    let cfg = Config::load_or_create()?;
    let ports = [cfg.deskflow.port.to_string(), cfg.service.ctrl_port.to_string()];
    let privates = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"];
    let rules: Vec<String> = ports
        .iter()
        .flat_map(|p| {
            privates.iter().map(move |cidr| {
                format!("ufw allow in proto tcp from {cidr} to any port {p} comment omarchy-share")
            })
        })
        .collect();

    match action {
        FirewallAction::AllowLan { apply } => {
            if apply {
                for rule in &rules {
                    println!("$ sudo {rule}");
                    let status = Command::new("sudo")
                        .args(rule.split_whitespace())
                        .status();
                    match status {
                        Ok(s) if s.success() => {}
                        Ok(s) => {
                            return Err(omarchy_share::Error::Config(format!(
                                "sudo {rule} failed ({s})"
                            )))
                        }
                        Err(e) => return Err(omarchy_share::Error::Ipc(format!("sudo: {e}"))),
                    }
                }
                let _ = Command::new("sudo").arg("ufw").arg("reload").status();
                println!("applied; note: also allow mDNS inbound if needed (udp 5353, usually covered by the multicast rule)");
            } else {
                println!(
                    "To let paired Omarchy machines in (LAN only, TCP {}):",
                    ports.join(",")
                );
                for r in &rules {
                    println!("  sudo {r}");
                }
                println!("  sudo ufw reload");
                println!("\nRe-run with --apply to execute.");
            }
            Ok(())
        }
        FirewallAction::Status => {
            let rules_file = std::fs::read_to_string("/etc/ufw/user.rules").unwrap_or_default();
            let missing: Vec<&String> = ports.iter().filter(|p| !rules_file.contains(*p)).collect();
            if missing.is_empty() {
                println!("OK: ports {} allowed in ufw", ports.join(","));
            } else {
                println!(
                    "NOT ALLOWED: ports {} missing from ufw (run: omarchy-share firewall allow-lan)",
                    missing.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(",")
                );
            }
            Ok(())
        }
    }
}

fn cmd_logs(lines: usize) -> omarchy_share::Result<()> {
    if systemd_unit_enabled() {
        let out = Command::new("journalctl")
            .args(["--user", "-u", "omarchy-share", "-n", &lines.to_string(), "--no-pager"])
            .status();
        if matches!(out, Ok(s) if s.success()) {
            return Ok(());
        }
    }
    let log = paths::daemon_log();
    if !log.exists() {
        println!("no log file at {} (daemon never started manually)", log.display());
        return Ok(());
    }
    let content = std::fs::read_to_string(&log)?;
    let all: Vec<&str> = content.lines().collect();
    let start = all.len().saturating_sub(lines);
    for l in &all[start..] {
        println!("{l}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn systemd_unit_enabled() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-enabled", "omarchy-share"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn daemon_binary() -> Option<PathBuf> {
    if let Ok(v) = std::env::var("OMARCHY_SHARE_DAEMON") {
        let p = PathBuf::from(v);
        if p.is_file() {
            return Some(p);
        }
    }
    // sibling of this binary (cargo target/debug layout, or ~/.local/bin)
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe
            .parent()
            .map(|d| d.join(DAEMON_NAME))
            .filter(|p| p.is_file());
        if let Some(p) = sibling {
            return Some(p);
        }
    }
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .map(|d| PathBuf::from(d).join(DAEMON_NAME))
        .find(|p| p.is_file())
}

fn start_daemon_manual() -> omarchy_share::Result<()> {
    let bin = daemon_binary()
        .ok_or_else(|| omarchy_share::Error::NotFound("omarchy-shared binary not found".into()))?;
    paths::ensure(true)?;
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::daemon_log())
        .ok();
    let mut cmd = Command::new(&bin);
    cmd.stdin(std::process::Stdio::null());
    if let Some(f) = log_file {
        cmd.stdout(std::process::Stdio::from(f.try_clone()?));
        cmd.stderr(std::process::Stdio::from(f));
    } else {
        cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| omarchy_share::Error::Ipc(format!("cannot spawn {}: {e}", bin.display())))
}

fn wait_for_daemon() {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if daemon_reachable() {
            println!("daemon running");
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("daemon did not become reachable within 15s; check: omarchy-share logs");
}

fn read_pid_file() -> Option<u32> {
    std::fs::read_to_string(paths::pid_file())
        .ok()
        .and_then(|s| s.trim().parse().ok())
}

// silence unused warnings for helpers used by future subcommands
#[allow(dead_code)]
fn unused_duration_helper() -> Duration {
    IPC_TIMEOUT
}