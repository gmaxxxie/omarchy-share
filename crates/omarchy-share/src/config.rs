//! User-owned configuration: `~/.config/omarchy-share/config.toml`.
//!
//! This is the *only* place role, identity, pairing/trust, topology,
//! clipboard and service settings live. Generated Deskflow files are
//! separate (see [`crate::deskflow`]).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths;
use crate::SCHEMA_VERSION;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Server,
    #[default]
    Client,
}

/// Relative position of a client screen, as seen from the server screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Topology {
    Left,
    Right,
    Top,
    Bottom,
}

impl Default for Topology {
    fn default() -> Self {
        Topology::Right
    }
}

impl Topology {
    /// Deskflow `links` direction keyword.
    pub fn deskflow_keyword(self) -> &'static str {
        match self {
            Topology::Left => "left",
            Topology::Right => "right",
            Topology::Top => "top",
            Topology::Bottom => "bottom",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    /// Our control-channel TCP port (pairing, clipboard, metadata).
    pub ctrl_port: u16,
    /// Optional interface to bind both the control channel and, when set,
    /// reported to Deskflow (`core/interface`). Empty = auto-detect LAN IP.
    pub bind_interface: Option<String>,
}

impl Default for Service {
    fn default() -> Self {
        Service {
            ctrl_port: 24_881,
            bind_interface: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DeskflowCfg {
    /// Deskflow engine TCP port.
    pub port: u16,
    /// TLS between engine peers (strongly recommended).
    pub tls: bool,
    /// Verify peer engine certificates against deskflow's fingerprint DB.
    /// Default true (production). Pairing seeds the DBs (P6); temporarily
    /// disable only on trusted LANs for testing.
    pub check_peers: bool,
}

impl Default for DeskflowCfg {
    fn default() -> Self {
        DeskflowCfg {
            port: 24_800,
            tls: true,
            check_peers: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardCfg {
    pub enabled: bool,
}

impl Default for ClipboardCfg {
    fn default() -> Self {
        ClipboardCfg { enabled: true }
    }
}

/// A device we may share input/clipboard with, after explicit approval.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TrustedDevice {
    pub id: String,
    pub name: String,
    /// TLS certificate fingerprint of the peer (exchanged at pairing).
    pub fingerprint: Option<String>,
    pub last_addr: Option<String>,
    /// Control-channel port the peer listens on (server side at pairing).
    pub ctrl_port: Option<u16>,
    pub paired_at: Option<String>,
    /// Position relative to the server screen. `None` ⇒ default (right).
    pub topology: Option<Topology>,
}

impl Default for TrustedDevice {
    fn default() -> Self {
        TrustedDevice {
            id: String::new(),
            name: String::new(),
            fingerprint: None,
            last_addr: None,
            ctrl_port: None,
            paired_at: None,
            topology: None,
        }
    }
}

impl TrustedDevice {
    pub fn topology_or_default(&self) -> Topology {
        self.topology.unwrap_or_default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub schema_version: u32,
    pub role: Role,
    pub identity: Identity,
    pub service: Service,
    pub deskflow: DeskflowCfg,
    pub clipboard: ClipboardCfg,
    pub trusted_devices: Vec<TrustedDevice>,
    /// Where this config lives (not serialized).
    #[serde(skip)]
    pub path: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            schema_version: SCHEMA_VERSION,
            role: Role::default(),
            identity: Identity {
                name: default_hostname(),
                id: uuid::Uuid::new_v4().to_string(),
            },
            service: Service::default(),
            deskflow: DeskflowCfg::default(),
            clipboard: ClipboardCfg::default(),
            trusted_devices: Vec::new(),
            path: paths::config_file(),
        }
    }
}

impl Config {
    /// Create an unpersisted default config at `path` (used by tests).
    pub fn new_at(path: impl Into<PathBuf>) -> Self {
        let mut cfg = Config::default();
        cfg.path = path.into();
        cfg
    }

    /// Load from `path`, validating schema. Missing file ⇒ `NotFound`.
    pub fn load_at(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .map_err(|e| Error::Io(e))?;
        let mut cfg: Config = toml::from_str(&raw)?;
        cfg.path = path.to_path_buf();
        cfg.validate()?;
        Ok(cfg)
    }

    /// Load the default config file. Missing file ⇒ `NotFound`.
    pub fn load() -> Result<Self> {
        Self::load_at(&paths::config_file())
    }

    /// Load, creating a default (unconfigured) config if absent.
    pub fn load_or_create() -> Result<Self> {
        if paths::config_file().exists() {
            return Self::load();
        }
        let cfg = Config::default();
        cfg.save()?;
        Ok(cfg)
    }

    /// Whether the config file exists on disk.
    pub fn file_exists() -> bool {
        paths::config_file().exists()
    }

    /// Persist to `self.path` (atomic, mode 0600).
    pub fn save(&self) -> Result<()> {
        self.validate()?;
        paths::ensure(false)?;
        let data = toml::to_string_pretty(self)?;
        paths::atomic_write(&self.path, data.as_bytes())
    }

    /// Validate for internal consistency and safe ranges.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(Error::Config(format!(
                "unsupported schema_version {} (expected {SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        if self.identity.name.trim().is_empty() {
            return Err(Error::Config("identity.name must not be empty".into()));
        }
        if self.identity.name.len() > 128 {
            return Err(Error::Config("identity.name too long".into()));
        }
        if self.identity.id.trim().is_empty() {
            return Err(Error::Config("identity.id must not be empty".into()));
        }
        port_ok(self.service.ctrl_port, "service.ctrl_port")?;
        port_ok(self.deskflow.port, "deskflow.port")?;
        if self.deskflow.port == self.service.ctrl_port {
            return Err(Error::Config(
                "deskflow.port must differ from service.ctrl_port".into(),
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for d in &self.trusted_devices {
            if d.id.trim().is_empty() || !seen.insert(d.id.clone()) {
                return Err(Error::Config(format!(
                    "duplicate or empty trusted device id {:?}",
                    d.id
                )));
            }
            if d.name.trim().is_empty() {
                return Err(Error::Config(format!(
                    "trusted device {:?} has empty name",
                    d.id
                )));
            }
        }
        Ok(())
    }

    /// Switch role (persists). Returns the previous role.
    pub fn set_role(&mut self, role: Role) -> Result<Role> {
        let prev = self.role;
        self.role = role;
        self.save()?;
        Ok(prev)
    }

    /// Add (or update by id) a trusted device and persist.
    pub fn upsert_trusted(&mut self, dev: TrustedDevice) -> Result<()> {
        if let Some(existing) = self.trusted_devices.iter_mut().find(|d| d.id == dev.id) {
            *existing = dev;
        } else {
            self.trusted_devices.push(dev);
        }
        self.save()
    }

    /// Remove a trusted device by id and persist. Returns whether removed.
    pub fn remove_trusted(&mut self, id: &str) -> Result<bool> {
        let before = self.trusted_devices.len();
        self.trusted_devices.retain(|d| d.id != id);
        let changed = self.trusted_devices.len() != before;
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    /// Human label for the role.
    pub fn role_label(&self) -> &'static str {
        match self.role {
            Role::Server => "server",
            Role::Client => "client",
        }
    }
}

fn port_ok(port: u16, field: &str) -> Result<()> {
    if !(1024..=65535).contains(&port) {
        return Err(Error::Config(format!(
            "{field}: port {port} out of range (1024-65535)"
        )));
    }
    Ok(())
}

/// Machine hostname, lowercased and sanitized, as the default identity name.
pub fn default_hostname() -> String {
    let raw = fs::read_to_string("/etc/hostname").unwrap_or_default();
    let env_name = std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty());
    let name = raw
        .trim()
        .split_whitespace()
        .next()
        .or(env_name.as_deref())
        .unwrap_or("omarchy-host");
    name.chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect::<String>()
        .to_lowercase()
        .trim_matches('-')
        .to_string()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_config() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("config.toml");
        (tmp, p)
    }

    #[test]
    fn roundtrip_and_defaults() {
        let (_t, p) = tmp_config();
        let cfg = Config::new_at(&p);
        assert_eq!(cfg.schema_version, SCHEMA_VERSION);
        assert_eq!(cfg.role, Role::Client);
        assert!(!cfg.identity.id.is_empty());
        assert_eq!(cfg.service.ctrl_port, 24_881);
        assert!(cfg.clipboard.enabled);
        assert_eq!(cfg.deskflow.port, 24_800);
        assert!(cfg.deskflow.tls);
        cfg.save().unwrap();

        let loaded = Config::load_at(&p).unwrap();
        assert_eq!(loaded.identity.id, cfg.identity.id);
        assert_eq!(loaded.role, cfg.role);
        assert!(loaded.validate().is_ok());
    }

    #[test]
    fn role_switch_persists() {
        let (_t, p) = tmp_config();
        let mut cfg = Config::new_at(&p);
        cfg.role = Role::Server;
        cfg.save().unwrap();
        let loaded = Config::load_at(&p).unwrap();
        assert_eq!(loaded.role, Role::Server);
        let prev = loaded.clone().set_role(Role::Client).unwrap();
        assert_eq!(prev, Role::Server);
        assert_eq!(Config::load_at(&p).unwrap().role, Role::Client);
    }

    #[test]
    fn validation_rejects_bad_config() {
        let (_t, p) = tmp_config();
        let mut cfg = Config::new_at(&p);
        // duplicate trusted ids
        cfg.trusted_devices = vec![
            TrustedDevice {
                id: "a".into(),
                name: "one".into(),
                ..Default::default()
            },
            TrustedDevice {
                id: "a".into(),
                name: "two".into(),
                ..Default::default()
            },
        ];
        assert!(cfg.validate().is_err());

        // out-of-range ports
        let mut cfg2 = Config::new_at(&p);
        cfg2.service.ctrl_port = 80;
        assert!(cfg2.validate().is_err());
        cfg2.service.ctrl_port = 24_881;
        cfg2.deskflow.port = 24_881; // same as ctrl
        assert!(cfg2.validate().is_err());
    }

    #[test]
    fn trusted_device_lifecycle() {
        let (_t, p) = tmp_config();
        let mut cfg = Config::new_at(&p);
        cfg.upsert_trusted(TrustedDevice {
            id: "dev-1".into(),
            name: "omarchy-b".into(),
            topology: Some(Topology::Left),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(cfg.trusted_devices.len(), 1);
        // update in place
        cfg.upsert_trusted(TrustedDevice {
            id: "dev-1".into(),
            name: "omarchy-b2".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(cfg.trusted_devices.len(), 1);
        assert_eq!(cfg.trusted_devices[0].name, "omarchy-b2");
        assert_eq!(cfg.trusted_devices[0].topology_or_default(), Topology::Right);
        assert!(cfg.remove_trusted("dev-1").unwrap());
        assert!(!cfg.remove_trusted("dev-1").unwrap());
        assert!(cfg.trusted_devices.is_empty());
    }

    #[test]
    fn topology_keywords() {
        assert_eq!(Topology::Left.deskflow_keyword(), "left");
        assert_eq!(Topology::Right.deskflow_keyword(), "right");
        assert_eq!(Topology::Top.deskflow_keyword(), "top");
        assert_eq!(Topology::Bottom.deskflow_keyword(), "bottom");
    }

    #[test]
    fn hostname_sanitized() {
        let name = default_hostname();
        assert!(!name.is_empty());
        assert!(name.chars().all(|c| c.is_alphanumeric() || c == '-'));
    }
}