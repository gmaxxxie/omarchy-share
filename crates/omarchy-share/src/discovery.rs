//! LAN discovery via Avahi (mDNS/DNS-SD).
//!
//! Announcer: a supervised `avahi-publish` child process, restartable on role
//! changes. Browser: a supervised `avahi-browse -rpt` child; its parseable
//! output lines are turned into [`DiscoveredService`] events.

use std::collections::HashMap;
use std::io::BufRead;
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

use tracing::{debug, warn};

use crate::error::{Error, Result};

/// mDNS service type we advertise on.
pub const SERVICE_TYPE: &str = "_omarchy-share._tcp";

/// A device discovered on the LAN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredService {
    /// mDNS instance name (the remote's identity name).
    pub name: String,
    /// Device id from TXT (identity), if advertised.
    pub id: Option<String>,
    /// role=server|client from TXT, if advertised.
    pub role: Option<String>,
    /// Address of the service (first IPv4 preferred).
    pub addr: Option<IpAddr>,
    /// Service port (our control port 24881).
    pub port: u16,
    /// Raw TXT key/value pairs.
    pub txt: HashMap<String, String>,
    /// Interface name (avahi reports it; empty when unknown).
    pub iface: String,
}

/// One avahi-browse parseable line, classified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseLine {
    Add {
        iface: String,
        proto: String,
        name: String,
        service_type: String,
    },
    Remove {
        iface: String,
        proto: String,
        name: String,
        service_type: String,
    },
    Resolve {
        iface: String,
        proto: String,
        name: String,
        service_type: String,
        host: String,
        addr: String,
        port: u16,
        txt: Vec<(String, String)>,
    },
    Other(String),
}

/// Parse one `avahi-browse -p -r -t` output line.
///
/// Format (semicolon-separated, verified against avahi 0.8):
/// `+;iface;proto;name;type;domain`
/// `-;iface;proto;name;type;domain`
/// `=;iface;proto;name;type;domain;host;addr;port;txtkey=value;txtkey=value;...`
pub fn parse_browse_line(line: &str) -> Option<BrowseLine> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return None;
    }
    // NOTE: TXT values we produce never contain ';'. Other publishers that
    // do would split here — acceptable for MVP discovery parsing.
    let fields: Vec<&str> = line.split(';').collect();
    match fields.first().copied() {
        Some("+") if fields.len() >= 6 => Some(BrowseLine::Add {
            iface: fields[1].to_string(),
            proto: fields[2].to_string(),
            name: fields[3].to_string(),
            service_type: fields[4].to_string(),
        }),
        Some("-") if fields.len() >= 6 => Some(BrowseLine::Remove {
            iface: fields[1].to_string(),
            proto: fields[2].to_string(),
            name: fields[3].to_string(),
            service_type: fields[4].to_string(),
        }),
        Some("=") if fields.len() >= 9 => {
            let port = fields[8].parse().unwrap_or(0);
            // TXT records arrive as one quoted, space-separated blob, e.g.
            // `"ver=1" "role=server" "name=Omarchy-A" …`
            let txt_raw = fields[9..].join(";");
            let txt: Vec<(String, String)> = txt_raw
                .split_whitespace()
                .filter_map(|tok| {
                    let tok = tok.trim_matches('"');
                    let mut it = tok.splitn(2, '=');
                    Some((it.next()?.to_string(), it.next().unwrap_or("").to_string()))
                })
                .collect();
            Some(BrowseLine::Resolve {
                iface: fields[1].to_string(),
                proto: fields[2].to_string(),
                name: fields[3].to_string(),
                service_type: fields[4].to_string(),
                host: fields[6].to_string(),
                addr: fields[7].to_string(),
                port,
                txt,
            })
        }
        Some(_) | None => None,
    }
}

/// Fold browse lines into a set of currently-visible services (by iface+proto+name).
pub struct BrowseTable {
    services: HashMap<String, DiscoveredService>,
}

impl BrowseTable {
    pub fn new() -> Self {
        BrowseTable {
            services: HashMap::new(),
        }
    }

    fn key(iface: &str, proto: &str, name: &str) -> String {
        format!("{iface}|{proto}|{name}")
    }

    /// Apply one parsed line; returns true when the table changed.
    pub fn apply(&mut self, line: BrowseLine) -> bool {
        match line {
            BrowseLine::Add { iface, proto, name, service_type } => {
                if service_type != SERVICE_TYPE {
                    return false;
                }
                self.services
                    .entry(Self::key(&iface, &proto, &name))
                    .or_insert_with(|| DiscoveredService {
                        name,
                        id: None,
                        role: None,
                        addr: None,
                        port: 0,
                        txt: HashMap::new(),
                        iface,
                    });
                true
            }
            BrowseLine::Remove { iface, proto, name, service_type } => {
                if service_type != SERVICE_TYPE {
                    return false;
                }
                self.services.remove(&Self::key(&iface, &proto, &name)).is_some()
            }
            BrowseLine::Resolve { iface, proto, name, service_type, host: _, addr, port, txt } => {
                if service_type != SERVICE_TYPE {
                    return false;
                }
                let txt_map: HashMap<String, String> = txt.into_iter().collect();
                let id = txt_map.get("id").cloned();
                let role = txt_map.get("role").cloned();
                let parsed_addr: Option<IpAddr> = addr
                    .split('%') // strip scope id (fe80::1%wlp2s0)
                    .next()
                    .and_then(|a| a.parse().ok());
                let entry = self
                    .services
                    .entry(Self::key(&iface, &proto, &name))
                    .or_insert_with(|| DiscoveredService {
                        name,
                        id: None,
                        role: None,
                        addr: None,
                        port: 0,
                        txt: HashMap::new(),
                        iface,
                    });
                entry.id = id.or(entry.id.clone());
                entry.role = role.or(entry.role.clone());
                entry.txt = txt_map;
                // prefer IPv4
                if entry.addr.filter(|a| !a.is_ipv4()).is_some() || entry.addr.is_none() {
                    if let Some(ip) = parsed_addr {
                        entry.addr = Some(ip);
                    }
                }
                if port != 0 {
                    entry.port = port;
                }
                true
            }
            BrowseLine::Other(_) => false,
        }
    }

    pub fn services(&self) -> Vec<DiscoveredService> {
        let mut v: Vec<DiscoveredService> = self.services.values().cloned().collect();
        // Drop loopback and tailscale interfaces (not part of the trusted LAN
        // story) and prefer IPv4; dedupe by identity name.
        v.retain(|s| !s.iface.eq_ignore_ascii_case("lo") && !s.iface.contains("tailscale"));
        v.sort_by_key(|s| (s.addr.map(|a| !a.is_ipv4()).unwrap_or(true), s.name.clone()));
        let mut seen = std::collections::HashSet::new();
        v.retain(|s| seen.insert(s.name.clone()));
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
}

impl Default for BrowseTable {
    fn default() -> Self {
        Self::new()
    }
}

/// Spawn `avahi-publish` advertising this host. Returns the child process.
pub fn spawn_announce(
    instance_name: &str,
    role: &str,
    id: &str,
    port: u16,
    deskflow_port: u16,
) -> Result<Child> {
    let mut cmd = Command::new(find_on_path("avahi-publish").ok_or_else(|| {
        Error::NotFound("avahi-publish not found (install avahi)".into())
    })?);
    // avahi-publish publishes on all interfaces (no iface flag in 0.8);
    // clients filter loopback/tailscale and prefer IPv4 at browse time.
    cmd.arg("-s")
        .arg(instance_name)
        .arg(SERVICE_TYPE)
        .arg(port.to_string())
        .arg("ver=1")
        .arg(format!("role={role}"))
        .arg(format!("name={instance_name}"))
        .arg(format!("id={id}"))
        .arg(format!("dfport={deskflow_port}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    debug!("announcing {:?}", cmd);
    cmd.spawn().map_err(|e| Error::Io(e))
}

/// Build the browse command arguments (no subprocess spawn; pure builder).
pub fn browse_command_args() -> Vec<String> {
    vec!["-rpt".into(), SERVICE_TYPE.to_string()]
}

/// Spawn `avahi-browse -rpt` and forward parsed events to `tx`.
pub fn spawn_browse(tx: Sender<BrowseLine>) -> Result<Child> {
    let mut cmd = Command::new(find_on_path("avahi-browse").ok_or_else(|| {
        Error::NotFound("avahi-browse not found (install avahi)".into())
    })?);
    cmd.args(browse_command_args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| Error::Io(e))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::Ipc("no stdout from avahi-browse".into()))?;
    std::thread::spawn(move || {
        let reader = std::io::BufReader::new(stdout);
        for line in reader.lines() {
            match line {
                Ok(l) => {
                    if let Some(parsed) = parse_browse_line(&l) {
                        let dropped = tx.send(parsed).is_err();
                        if dropped {
                            break;
                        }
                    }
                }
                Err(e) => {
                    debug!("avahi-browse read error: {e}");
                    break;
                }
            }
        }
    });
    Ok(child)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::var("PATH").unwrap_or_default().split(':').find_map(|d| {
        if d.is_empty() {
            return None;
        }
        let cand = PathBuf::from(d).join(name);
        cand.is_file().then_some(cand)
    })
}

/// Watch a child for early exit (log only).
pub fn watch_child(label: String, mut child: Child) {
    std::thread::spawn(move || {
        match child.wait() {
            Ok(status) => warn!("{label} exited with {status}"),
            Err(e) => warn!("{label} wait error: {e}"),
        }
    });
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const ADD: &str = "+;wlp2s0;IPv4;Omarchy-A;_omarchy-share._tcp;local";
    const REMOVE: &str = "-;wlp2s0;IPv4;Omarchy-A;_omarchy-share._tcp;local";
    const RESOLVE: &str =
        "=;wlp2s0;IPv4;Omarchy-A;_omarchy-share._tcp;local;omarchy-a.local;192.168.1.20;24881;\"ver=1\" \"role=server\" \"name=Omarchy-A\" \"id=abc-123\" \"dfport=24800\"";
    const RESOLVE_V6: &str =
        "=;wlp2s0;IPv4;Omarchy-A;_omarchy-share._tcp;local;omarchy-a.local;fe80::1%wlp2s0;24881;\"ver=1\" \"role=server\" \"name=Omarchy-A\" \"id=abc-123\" \"dfport=24800\"";
    const IRRELEVANT: &str = "+;wlp2s0;IPv4;Something;_other._tcp;local";

    #[test]
    fn parses_add_remove_resolve() {
        assert!(matches!(parse_browse_line(ADD), Some(BrowseLine::Add { .. })));
        assert!(matches!(parse_browse_line(REMOVE), Some(BrowseLine::Remove { .. })));
        match parse_browse_line(RESOLVE) {
            Some(BrowseLine::Resolve { port, txt, addr, .. }) => {
                assert_eq!(port, 24_881);
                assert_eq!(addr, "192.168.1.20");
                let t: HashMap<String, String> = txt.into_iter().collect();
                assert_eq!(t.get("ver").map(String::as_str), Some("1"));
            }
            other => panic!("expected resolve, got {other:?}"),
        }
    }

    #[test]
    fn ignores_garbage_and_other_services() {
        assert!(parse_browse_line("").is_none());
        assert!(parse_browse_line("not a line").is_none());
        let mut t = BrowseTable::new();
        assert!(!t.apply(BrowseLine::Other("x".into())));
        assert!(!t.apply(parse_browse_line(IRRELEVANT).unwrap()));
    }

    #[test]
    fn table_add_resolve_prefers_ipv4() {
        let mut t = BrowseTable::new();
        assert!(t.apply(parse_browse_line(ADD).unwrap()));
        t.apply(parse_browse_line(RESOLVE_V6).unwrap());
        t.apply(parse_browse_line(RESOLVE).unwrap());
        let svcs = t.services();
        assert_eq!(svcs.len(), 1);
        assert_eq!(svcs[0].name, "Omarchy-A");
        assert_eq!(svcs[0].id.as_deref(), Some("abc-123"));
        assert_eq!(svcs[0].role.as_deref(), Some("server"));
        assert_eq!(svcs[0].addr, Some("192.168.1.20".parse().unwrap()));
        assert_eq!(svcs[0].port, 24_881);
        assert_eq!(svcs[0].txt.get("dfport").map(String::as_str), Some("24800"));
    }

    #[test]
    fn table_remove_clears() {
        let mut t = BrowseTable::new();
        t.apply(parse_browse_line(ADD).unwrap());
        t.apply(parse_browse_line(RESOLVE).unwrap());
        assert_eq!(t.services().len(), 1);
        assert!(t.apply(parse_browse_line(REMOVE).unwrap()));
        assert!(t.services().is_empty());
    }

    #[test]
    fn announce_args_are_structured() {
        let args = browse_command_args();
        assert_eq!(args, vec!["-rpt", "_omarchy-share._tcp"]);
    }
}