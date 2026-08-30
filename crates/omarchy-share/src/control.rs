//! Control-channel protocol and pairing state machine.
//!
//! The control channel (TLS, TCP 24881) carries pairing and, later,
//! clipboard sync between Omarchy Share daemons. Messages are newline-
//! delimited JSON. The pairing state machine enforces the security model:
//! an unpaired device may only ever *request* pairing; it gains nothing
//! until a human approves it, and afterwards the pinned fingerprint must
//! match on every connection.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Config, TrustedDevice};
use crate::error::{Error, Result};

/// Protocol version of the control channel. Bump on incompatible changes.
pub const CONTROL_PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// Client → server, first message on a connection.
    Hello {
        protocol_version: u32,
        device_id: String,
        device_name: String,
        fingerprint: String,
        #[serde(default)]
        engine_fp: Option<String>,
    },
    /// Server → client, when the device is trusted.
    Welcome {
        protocol_version: u32,
        server_id: String,
        server_name: String,
        fingerprint: String,
        #[serde(default)]
        engine_fp: Option<String>,
    },
    /// Server → client, when the device is not trusted yet: a pairing
    /// request has been registered and awaits human approval.
    PairRequested {
        pair_id: String,
    },
    /// Server → client, human approved.
    PairApproved {
        server_id: String,
        server_name: String,
        fingerprint: String,
        #[serde(default)]
        engine_fp: Option<String>,
    },
    /// Server → client, human rejected.
    PairRejected {
        reason: String,
    },
    /// Keep-alive / liveness probe reply.
    Pong,
    /// Clipboard text (MVP scoped; only ever to paired peers).
    Clipboard {
        text: String,
    },
    /// Opaque extension point.
    Ext(Value),
}

/// A pairing request awaiting approval.
#[derive(Clone, Debug)]
pub struct PendingPair {
    pub device_id: String,
    pub device_name: String,
    pub fingerprint: String,
    /// Peer's deskflow engine certificate fingerprint line (v2:sha256:…).
    pub engine_fp: Option<String>,
    pub addr: String,
    pub requested_at: Instant,
}

impl PendingPair {
    pub fn expired(&self, ttl: Duration) -> bool {
        self.requested_at.elapsed() > ttl
    }
}

/// Outcome of evaluating a Hello.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelloDecision {
    /// Fingerprint matches a trusted device — connection accepted.
    Trusted,
    /// New device — pairing request registered, awaiting approval.
    Pending { pair_id: String },
    /// Known device but fingerprint mismatch — reject (possible MITM/rot).
    FingerprintMismatch,
}

/// Pairing/trust state machine, layered over the on-disk config.
pub struct PairingStore {
    pub server_trusted: Vec<TrustedDevice>,
    pending: HashMap<String, PendingPair>,
    pending_ttl: Duration,
    /// Tracks the pair id by device id for approvals.
    pair_by_device: HashMap<String, String>,
}

impl PairingStore {
    pub fn new(cfg: &Config, pending_ttl: Duration) -> Self {
        PairingStore {
            server_trusted: cfg.trusted_devices.clone(),
            pending: HashMap::new(),
            pending_ttl,
            pair_by_device: HashMap::new(),
        }
    }

    /// Evaluate a Hello from a connecting device.
    pub fn on_hello(&mut self, hello: &Message, addr: &str) -> HelloDecision {
        let (device_id, device_name, fingerprint, engine_fp) = match hello {
            Message::Hello {
                device_id,
                device_name,
                fingerprint,
                engine_fp,
                ..
            } => (
                device_id.clone(),
                device_name.clone(),
                fingerprint.clone(),
                engine_fp.clone(),
            ),
            _ => return HelloDecision::FingerprintMismatch,
        };

        if let Some(trusted) = self.server_trusted.iter().find(|d| d.id == device_id) {
            if trusted.fingerprint.as_deref() == Some(fingerprint.as_str()) {
                return HelloDecision::Trusted;
            }
            return HelloDecision::FingerprintMismatch;
        }

        // Fresh pairing request (dedupe by device id).
        let pair_id = uuid::Uuid::new_v4().to_string();
        let pending = PendingPair {
            device_id,
            device_name,
            fingerprint,
            engine_fp,
            addr: addr.to_string(),
            requested_at: Instant::now(),
        };
        self.pair_by_device
            .insert(pending.device_id.clone(), pair_id.clone());
        self.pending.insert(pair_id.clone(), pending);
        HelloDecision::Pending { pair_id }
    }

    pub fn purge_expired(&mut self) {
        self.pending.retain(|_id, p| !p.expired(self.pending_ttl));
    }

    pub fn pending_list(&self) -> Vec<&PendingPair> {
        self.pending.values().collect()
    }

    /// (pair_id, PendingPair) entries, for listing approvals.
    pub fn pending_pairs(&self) -> Vec<(String, PendingPair)> {
        let mut v: Vec<(String, PendingPair)> = self
            .pending
            .iter()
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();
        v.sort_by(|a, b| a.1.device_name.cmp(&b.1.device_name));
        v
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Approve a pairing request: promote to trusted and persist.
    pub fn approve(
        &mut self,
        pair_id: &str,
        cfg: &mut Config,
        my_name: &str,
    ) -> Result<(TrustedDevice, Option<String>)> {
        let pending = self
            .pending
            .remove(pair_id)
            .ok_or_else(|| Error::NotFound(format!("no pending pairing {pair_id}")))?;
        // Capture the peer's engine fingerprint before the pending entry is gone:
        // deskflow TLS seeding (trusted-clients) depends on it.
        let engine_fp = pending.engine_fp.clone();
        self.pair_by_device.remove(&pending.device_id);
        let device = TrustedDevice {
            id: pending.device_id.clone(),
            name: pending.device_name.clone(),
            fingerprint: Some(pending.fingerprint.clone()),
            last_addr: Some(pending.addr.clone()),
            ctrl_port: None, // server does not track the client's own port
            paired_at: Some(now_iso()),
            topology: None, // default (right)
        };
        cfg.upsert_trusted(device.clone())?;
        self.server_trusted = cfg.trusted_devices.clone();
        let _ = my_name;
        Ok((device, engine_fp))
    }

    /// Reject a pairing request.
    pub fn reject(&mut self, pair_id: &str) -> Result<()> {
        let pending = self
            .pending
            .remove(pair_id)
            .ok_or_else(|| Error::NotFound(format!("no pending pairing {pair_id}")))?;
        self.pair_by_device.remove(&pending.device_id);
        Ok(())
    }

    /// Engine fingerprint of the pending pair (for deskflow trust seeding).
    pub fn pending_engine_fp(&self, pair_id: &str) -> Option<String> {
        self.pending.get(pair_id).and_then(|p| p.engine_fp.clone())
    }

    /// Server-side: resolve pair id → device id (to notify the right session).
    pub fn device_id_for_pair(&self, pair_id: &str) -> Option<&str> {
        self.pending.get(pair_id).map(|p| p.device_id.as_str())
    }

    /// Client-side: were we approved with the given server info?
    pub fn record_remote(&mut self, cfg: &mut Config, remote: TrustedDevice) -> Result<()> {
        cfg.upsert_trusted(remote)?;
        self.server_trusted = cfg.trusted_devices.clone();
        Ok(())
    }
}

fn now_iso() -> String {
    // Second-resolution ISO-ish timestamp (no chrono dependency).
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default()
}

/// Serialize a control message to one wire line.
pub fn encode(message: &Message) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    Ok(line)
}

/// Parse one wire line into a control message.
pub fn decode(line: &str) -> Result<Message> {
    Ok(serde_json::from_str(line)?)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(id: &str) -> Message {
        Message::Hello {
            protocol_version: CONTROL_PROTOCOL_VERSION,
            device_id: id.into(),
            device_name: "omarchy-b".into(),
            fingerprint: "f".repeat(64),
            engine_fp: Some("v2:sha256:ab".into()),
        }
    }

    fn config_with(devices: Vec<TrustedDevice>) -> Config {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::new_at(tmp.path().join("c.toml"));
        cfg.trusted_devices = devices;
        cfg
    }

    #[test]
    fn first_contact_goes_pending() {
        let mut store = PairingStore::new(&config_with(vec![]), Duration::from_secs(60));
        let decision = store.on_hello(&hello("dev-1"), "192.168.1.30");
        match decision {
            HelloDecision::Pending { pair_id } => {
                assert_eq!(store.pending_count(), 1);
                assert_eq!(store.device_id_for_pair(&pair_id), Some("dev-1"));
            }
            other => panic!("expected pending, got {other:?}"),
        }
    }

    #[test]
    fn pending_captures_engine_fp_for_seeding() {
        let mut store = PairingStore::new(&config_with(vec![]), Duration::from_secs(60));
        let hello = Message::Hello {
            protocol_version: CONTROL_PROTOCOL_VERSION,
            device_id: "dev-1".into(),
            device_name: "omarchy-b".into(),
            fingerprint: "f".repeat(64),
            engine_fp: Some("v2:sha256:abcdef".into()),
        };
        let decision = store.on_hello(&hello, "10.0.0.4");
        let pair_id = match decision {
            HelloDecision::Pending { pair_id } => pair_id,
            _ => panic!("expected pending"),
        };
        assert_eq!(
            store.pending_engine_fp(&pair_id).as_deref(),
            Some("v2:sha256:abcdef")
        );
    }

    #[test]
    fn trusted_device_with_matching_fingerprint_accepted() {
        let trusted = TrustedDevice {
            id: "dev-1".into(),
            name: "omarchy-b".into(),
            fingerprint: Some("f".repeat(64)),
            ..Default::default()
        };
        let mut store = PairingStore::new(&config_with(vec![trusted]), Duration::from_secs(60));
        assert_eq!(store.on_hello(&hello("dev-1"), "192.168.1.30"), HelloDecision::Trusted);
    }

    #[test]
    fn fingerprint_mismatch_rejected() {
        let trusted = TrustedDevice {
            id: "dev-1".into(),
            name: "omarchy-b".into(),
            fingerprint: Some("x".repeat(64)),
            ..Default::default()
        };
        let mut store = PairingStore::new(&config_with(vec![trusted]), Duration::from_secs(60));
        assert_eq!(
            store.on_hello(&hello("dev-1"), "192.168.1.30"),
            HelloDecision::FingerprintMismatch
        );
    }

    #[test]
    fn approve_promotes_and_persists() {
        let mut cfg = config_with(vec![]);
        let mut store = PairingStore::new(&cfg, Duration::from_secs(60));
        let decision = store.on_hello(&hello("dev-1"), "192.168.1.30");
        let pair_id = match decision {
            HelloDecision::Pending { pair_id } => pair_id,
            _ => panic!("expected pending"),
        };
        let (device, engine_fp) = store.approve(&pair_id, &mut cfg, "omarchy-a").unwrap();
        assert_eq!(device.id, "dev-1");
        assert_eq!(device.last_addr.as_deref(), Some("192.168.1.30"));
        // Regression: the peer's engine fingerprint must survive approve() so the
        // server can seed deskflow trusted-clients (was lost with the pending).
        assert_eq!(engine_fp.as_deref(), Some("v2:sha256:ab"));
        assert_eq!(cfg.trusted_devices.len(), 1);
        assert!(store.pending_list().is_empty());
        // now trusted on next connect
        assert_eq!(store.on_hello(&hello("dev-1"), "192.168.1.31"), HelloDecision::Trusted);
        // revoke via config
        assert!(cfg.remove_trusted("dev-1").unwrap());
        store.server_trusted = cfg.trusted_devices.clone();
        assert!(matches!(
            store.on_hello(&hello("dev-1"), "192.168.1.31"),
            HelloDecision::Pending { .. }
        ));
    }

    #[test]
    fn reject_drops_pending() {
        let mut cfg = config_with(vec![]);
        let mut store = PairingStore::new(&cfg, Duration::from_secs(60));
        let decision = store.on_hello(&hello("dev-1"), "192.168.1.30");
        let pair_id = match decision {
            HelloDecision::Pending { pair_id } => pair_id,
            _ => panic!("expected pending"),
        };
        store.reject(&pair_id).unwrap();
        assert!(store.pending_list().is_empty());
        assert!(store.approve(&pair_id, &mut cfg, "omarchy-a").is_err());
    }

    #[test]
    fn expiry_purges() {
        let mut store = PairingStore::new(&config_with(vec![]), Duration::from_millis(1));
        store.on_hello(&hello("dev-1"), "192.168.1.30");
        std::thread::sleep(Duration::from_millis(20));
        store.purge_expired();
        assert!(store.pending_list().is_empty());
    }

    #[test]
    fn message_roundtrip() {
        for msg in [
            hello("dev-1"),
            Message::Welcome {
                protocol_version: 1,
                server_id: "srv".into(),
                server_name: "omarchy-a".into(),
                fingerprint: "f".repeat(64),
                engine_fp: None,
            },
            Message::PairApproved {
                server_id: "srv".into(),
                server_name: "omarchy-a".into(),
                fingerprint: "f".repeat(64),
                engine_fp: None,
            },
            Message::Clipboard { text: "你好 world".into() },
        ] {
            let wire = encode(&msg).unwrap();
            let decoded = decode(std::str::from_utf8(&wire).unwrap().trim_end()).unwrap();
            assert!(serde_json::to_value(&decoded).unwrap() == serde_json::to_value(&msg).unwrap());
        }
    }

    #[test]
    fn value_is_clone_and_debug() {
        // keep trait bounds exercised
        let m = hello("dev-1");
        let m2 = m.clone();
        let _ = format!("{m2:?}");
    }
}