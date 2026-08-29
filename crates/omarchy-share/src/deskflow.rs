//! The Deskflow adapter — the single home for all engine-specific behavior.
//!
//! Generates Deskflow's settings/layout files, locates the executable and
//! builds the process command line. Swapping engines later means replacing
//! this module only.

use std::io::{Read, Write};

use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tracing::{debug, warn};

use crate::config::{Config, Role};
use crate::error::{Error, Result};
use crate::paths;

/// Override env var for the deskflow binary directory (dev/testing).
const BIN_DIR_ENV: &str = "OMARCHY_SHARE_DESKFLOW_BIN";

#[derive(Clone, Debug)]
pub struct EnginePaths {
    /// Engine settings file (QSettings INI) passed to `deskflow-core -s`.
    pub settings_file: PathBuf,
    /// Server screen-layout config (server role only), referenced explicitly
    /// from the settings via `server.externalConfigFile`.
    pub layout_file: Option<PathBuf>,
    /// TLS material directory (cert + fingerprint DBs).
    pub tls_dir: PathBuf,
}

impl EnginePaths {
    /// Real locations under `~/.config/omarchy-share/deskflow`.
    pub fn new() -> Self {
        Self::with_base(paths::deskflow_dir())
    }

    /// Testable construction under an arbitrary base directory.
    pub fn with_base(base: impl Into<PathBuf>) -> Self {
        let dir = base.into();
        EnginePaths {
            settings_file: dir.join("deskflow-server.conf"),
            layout_file: Some(dir.join("layout-server.conf")),
            tls_dir: dir.join("tls"),
        }
    }

    fn for_mode(&self, role: Role) -> Self {
        let mode = match role {
            Role::Server => "server",
            Role::Client => "client",
        };
        let mut p = self.clone();
        p.settings_file = p.settings_file.with_file_name(format!("deskflow-{mode}.conf"));
        p
    }
}

/// Locate the Deskflow core executable.
///
/// Priority: `OMARCHY_SHARE_DESKFLOW_BIN` environment variable (may point at
/// the binary directory or the binary itself) → `deskflow-core` on PATH →
/// `deskflow` on PATH (GUI binary that understands `--help` but we prefer
/// the core).
pub fn detect_binary() -> Result<PathBuf> {
    if let Ok(v) = std::env::var(BIN_DIR_ENV) {
        if !v.is_empty() {
            let p = PathBuf::from(&v);
            let cand = if p.is_dir() {
                p.join("deskflow-core")
            } else {
                p.clone()
            };
            if cand.is_file() {
                return Ok(cand);
            }
            return Err(Error::Deskflow(format!(
                "{BIN_DIR_ENV} set but {cand:?} is not an executable file"
            )));
        }
    }
    for name in ["deskflow-core", "deskflow"] {
        if let Some(p) = find_on_path(name) {
            return Ok(p);
        }
    }
    Err(Error::Deskflow(
        "deskflow-core not found on PATH (install the deskflow package)".into(),
    ))
}

/// Running version string, e.g. "1.26.0". Falls back to "unknown" on any
/// parse failure (never fails hard — doctor reports the problem instead).
pub fn detect_version(bin: &Path) -> String {
    let mut cmd = Command::new(bin);
    cmd.arg("--version").stdout(Stdio::piped()).stderr(Stdio::null());
    match run_checked(cmd, std::time::Duration::from_secs(5)) {
        Ok(Some(out)) => {
            let first = out.lines().next().unwrap_or("").trim();
            first
                .split_whitespace()
                .find(|t| t.chars().all(|c| c.is_ascii_digit() || c == '.'))
                .map(|s| s.to_string())
                .unwrap_or_else(|| first.to_string())
        }
        _ => "unknown".to_string(),
    }
}

/// Build the `deskflow-core` command line for the given role.
pub fn engine_command(role: Role, paths: &EnginePaths) -> Result<Command> {
    let bin = detect_binary()?;
    let p = paths.for_mode(role);
    let mut cmd = Command::new(&bin);
    // single-instance lock is global across modes; always allow a fresh
    // instance (pairings/same-box testing depend on it)
    cmd.arg("--new-instance");
    match role {
        Role::Server => {
            cmd.arg("server").arg("-s").arg(&p.settings_file);
        }
        Role::Client => {
            cmd.arg("client").arg("-s").arg(&p.settings_file);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit()) // journald / daemon log
        .env("XDG_RUNTIME_DIR", crate::paths::wayland_runtime())
        .env("WAYLAND_DISPLAY", crate::paths::wayland_display());
    debug!("engine command: {:?} {:?} -s {:?}", bin, match role {
        Role::Server => "server",
        Role::Client => "client",
    }, p.settings_file);
    Ok(cmd)
}

/// Write Deskflow settings (QSettings INI) + server layout (synergy format).
///
/// `lan_ip`: optional address to bind the engine to (`core/interface`),
/// limiting exposure to the LAN.
pub fn generate_config(
    cfg: &Config,
    paths: &EnginePaths,
    lan_ip: Option<&str>,
    client_server_addr: Option<&str>,
) -> Result<()> {
    paths::ensure(false)?;
    std::fs::create_dir_all(&paths.tls_dir)?;
    let mode_paths = paths.for_mode(cfg.role);
    let tls_enabled = cfg.deskflow.tls;

    match cfg.role {
        Role::Server => {
            let ip_line = lan_ip
                .or(cfg.service.bind_interface.as_deref())
                .map(|ip| format!("interface={ip}\n"))
                .unwrap_or_default();
            let settings = format!(
                "[core]\ncoreMode=server\ncomputerName={name}\n{ip_line}\n\
                 [server]\nexternalConfig=true\nexternalConfigFile={layout}\n\
                 [security]\ntlsEnabled={tls}\ncheckPeerFingerprints={check}\ncertificate={cert}\n\
                 [daemon]\nlogLevel=info\n",
                name = cfg.identity.name,
                layout = mode_paths.layout_file.as_ref().unwrap().display(),
                tls = tls_enabled,
                check = cfg.deskflow.check_peers,
                cert = paths.tls_dir.join("deskflow.pem").display(),
            );
            write_0600(&mode_paths.settings_file, settings.as_bytes())?;
            let layout = render_layout(cfg);
            write_0600(
                mode_paths.layout_file.as_ref().unwrap(),
                layout.as_bytes(),
            )?;
        }
        Role::Client => {
            let addr = client_server_addr.ok_or_else(|| {
                Error::Deskflow(
                    "client mode requires a server address (pairing/discovery first)".into(),
                )
            })?;
            if tls_enabled {
                ensure_deskflow_cert(&paths.tls_dir, &cfg.identity.name)?;
            }
            let settings = format!(
                "[core]\ncoreMode=client\ncomputerName={name}\n\
                 [client]\nremoteHost={addr}\n\
                 [security]\ntlsEnabled={tls}\ncheckPeerFingerprints={check}\ncertificate={cert}\n\
                 [daemon]\nlogLevel=info\n",
                name = cfg.identity.name,
                tls = tls_enabled,
                check = cfg.deskflow.check_peers,
                cert = paths.tls_dir.join("deskflow.pem").display(),
            );
            write_0600(&mode_paths.settings_file, settings.as_bytes())?;
        }
    }
    Ok(())
}

/// Create a `deskflow.pem` (private key + certificate) for the client when
/// TLS is enabled; deskflow-core does not self-generate client certs.
pub fn ensure_deskflow_cert(tls_dir: &Path, name: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(tls_dir)?;
    let pem_path = tls_dir.join("deskflow.pem");
    if pem_path.exists() {
        return Ok(());
    }
    let key = rcgen::KeyPair::generate().map_err(|e| Error::Deskflow(format!("keygen: {e}")))?;
    let mut params = rcgen::CertificateParams::new(vec![])
        .map_err(|e| Error::Deskflow(format!("cert params: {e}")))?;
    params.distinguished_name.push(rcgen::DnType::CommonName, name);
    let cert_d = params
        .self_signed(&key)
        .map_err(|e| Error::Deskflow(format!("self-sign: {e}")))?;
    let key_pem = deskflow_pem_encode("PRIVATE KEY", &key.serialize_der());
    let cert_pem = cert_d.pem();
    let mut f = std::fs::File::create(&pem_path)?;
    use std::io::Write;
    f.write_all(key_pem.as_bytes())?;
    f.write_all(cert_pem.as_bytes())?;
    let mut perm = f.metadata()?.permissions();
    perm.set_mode(0o600);
    f.set_permissions(perm)?;
    Ok(())
}

fn deskflow_pem_encode(label: &str, der: &[u8]) -> String {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// Render the synergy-style server layout from the trusted device list.
/// Every trusted device is placed at its topology (default: right).
pub fn render_layout(cfg: &Config) -> String {
    let name = &cfg.identity.name;
    let mut out = String::new();
    out.push_str("section: screens\n");
    out.push_str(&format!("    {name}:\n"));
    for d in &cfg.trusted_devices {
        out.push_str(&format!("    {}:\n", sanitize_screen(d.name.trim())));
    }
    out.push_str("end\n");

    out.push_str("\nsection: links\n");
    out.push_str(&format!("    {name}:\n"));
    for d in &cfg.trusted_devices {
        let dir = d.topology_or_default().deskflow_keyword();
        out.push_str(&format!("        {dir} = {}\n", sanitize_screen(d.name.trim())));
    }
    out.push_str("end\n");

    out.push_str("\nsection: options\n    protocol = barrier\nend\n");
    out
}

/// Screen names appear inside the layout; restrict to safe characters.
fn sanitize_screen(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

fn write_0600(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::File::create(path)?;
    f.write_all(data)?;
    let mut perm = f.metadata()?.permissions();
    perm.set_mode(0o600);
    f.set_permissions(perm)?;
    Ok(())
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(':') {
        if dir.is_empty() {
            continue;
        }
        let cand = PathBuf::from(dir).join(name);
        if cand.is_file() {
            if let Ok(md) = std::fs::metadata(&cand) {
                use std::os::unix::fs::PermissionsExt;
                if md.permissions().mode() & 0o111 != 0 {
                    return Some(cand);
                }
            }
        }
    }
    None
}

/// Run a command with a timeout (poll-based), returning trimmed stdout.
pub fn run_checked(mut cmd: Command, timeout: std::time::Duration) -> Result<Option<String>> {
    // Always capture stdout; callers that need inherited output pass it via
    // their own child handling (this helper is for short query commands).
    cmd.stdout(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::Deskflow(format!("spawn failed: {e}")))?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = Vec::new();
                if let Some(mut so) = child.stdout.take() {
                    let _ = std::io::Read::take(&mut so, 64 * 1024).read_to_end(&mut out);
                }
                debug!("command exited with {status:?}");
                let s = String::from_utf8_lossy(&out).trim().to_string();
                return Ok(if s.is_empty() { None } else { Some(s) });
            }
            Ok(None) => {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Deskflow("command timed out".into()));
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                warn!("try_wait failed: {e}");
                return Err(Error::Deskflow(format!("wait failed: {e}")));
            }
        }
    }
}

/// Read the cert DER from our `deskflow.pem` (private key + cert combined).
fn deskflow_cert_der(tls_dir: &Path) -> Option<Vec<u8>> {
    let pem_path = tls_dir.join("deskflow.pem");
    let pem = std::fs::read_to_string(&pem_path).ok()?;
    let cert = rustls_pemfile::certs(&mut pem.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?
        .into_iter()
        .next()?;
    Some(cert.as_ref().to_vec())
}

/// The deskflow fingerprint DB line for our own engine certificate, e.g.
/// `v2:sha256:abcd…` (deskflow stores peer-cert SHA-256 in this format).
pub fn engine_fingerprint_line(tls_dir: &Path) -> Option<String> {
    let der = deskflow_cert_der(tls_dir)?;
    let mut hasher = sha2::Sha256::new();
    hasher.update(&der);
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Some(format!("v2:sha256:{hex}"))
}

/// Write/append a peer engine fingerprint into a deskflow trust DB
/// (trusted-servers on the client, trusted-clients on the server). Merges
/// without duplicates; mode 0600.
pub fn seed_fingerprint(db_path: &Path, line: &str) -> Result<()> {
    let mut existing = std::fs::read_to_string(db_path).unwrap_or_default();
    let mut lines = existing
        .lines()
        .map(|l| l.to_string())
        .collect::<Vec<String>>();
    if !lines.iter().any(|l| l == line) {
        lines.push(line.to_string());
    }
    existing = lines.join("\n");
    if !existing.is_empty() {
        existing.push('\n');
    }
    write_0600(db_path, existing.as_bytes())
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Topology};

    fn server_config() -> Config {
        let mut cfg = Config::new_at(paths::config_file());
        cfg.role = Role::Server;
        cfg.trusted_devices = vec![
            crate::TrustedDevice {
                id: "dev-1".into(),
                name: "omarchy-b".into(),
                topology: Some(Topology::Right),
                ..Default::default()
            },
            crate::TrustedDevice {
                id: "dev-2".into(),
                name: "omarchy-c".into(),
                topology: Some(Topology::Left),
                ..Default::default()
            },
        ];
        cfg
    }

    #[test]
    fn layout_has_screens_links_and_directions() {
        let cfg = server_config();
        let layout = render_layout(&cfg);
        assert!(layout.contains("section: screens"));
        assert!(layout.contains("    omarchy-")); // at least the local screen
        assert!(layout.contains("section: links"));
        assert!(layout.contains("right = omarchy-b"));
        assert!(layout.contains("left = omarchy-c"));
        assert!(layout.contains("protocol = barrier"));
    }

    #[test]
    fn layout_orders_devices_and_sanitizes_names() {
        let mut cfg = server_config();
        cfg.trusted_devices[0].name = "b@d name/1".to_string();
        let layout = render_layout(&cfg);
        assert!(layout.contains("b-d-name-1"));
        assert!(!layout.contains("b@d"));
    }

    #[test]
    fn client_config_requires_address() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::new_at(tmp.path().join("config.toml"));
        cfg.role = Role::Client;
        let paths = EnginePaths::with_base(tmp.path().join("df"));
        // no address → error
        assert!(generate_config(&cfg, &paths, None, None).is_err());
        // with address → writes settings file
        generate_config(&cfg, &paths, None, Some("192.168.1.5")).unwrap();
        let settings_file = paths.for_mode(Role::Client).settings_file;
        let content = std::fs::read_to_string(&settings_file).unwrap();
        assert!(content.contains("coreMode=client"));
        assert!(content.contains("remoteHost=192.168.1.5"));
    }

    #[test]
    fn server_config_writes_both_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::new_at(tmp.path().join("config.toml"));
        cfg.role = Role::Server;
        cfg.identity.name = "omarchy-a".to_string();
        cfg.trusted_devices.push(crate::TrustedDevice {
            id: "d1".into(),
            name: "omarchy-b".into(),
            ..Default::default()
        });
        let paths = EnginePaths::with_base(tmp.path().join("df"));
        generate_config(&cfg, &paths, Some("192.168.1.20"), None).unwrap();
        let settings = std::fs::read_to_string(paths.for_mode(Role::Server).settings_file).unwrap();
        assert!(settings.contains("coreMode=server"));
        assert!(settings.contains("interface=192.168.1.20"));
        assert!(settings.contains("externalConfig=true"));
        assert!(settings.contains("computerName=omarchy-a"));
        let layout = std::fs::read_to_string(paths.layout_file.unwrap()).unwrap();
        assert!(layout.contains("right = omarchy-b"));
    }

    #[test]
    fn fingerprint_line_and_seed_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let tls = tmp.path().join("tls");
        std::fs::create_dir_all(&tls).unwrap();
        // build a deskflow.pem (key + cert) with rcgen like ensure_deskflow_cert
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec![]).unwrap();
        params.distinguished_name.push(rcgen::DnType::CommonName, "omarchy-b");
        let cert = params.self_signed(&key).unwrap();
        let mut pem = deskflow_pem_encode("PRIVATE KEY", &key.serialize_der());
        pem.push_str(&cert.pem());
        std::fs::write(tls.join("deskflow.pem"), pem).unwrap();

        let line = engine_fingerprint_line(&tls).expect("engine fingerprint line");
        assert!(line.starts_with("v2:sha256:"), "{line}");
        assert_eq!(line.len(), "v2:sha256:".len() + 64);

        let db = tls.join("trusted-clients");
        seed_fingerprint(&db, &line).unwrap();
        seed_fingerprint(&db, &line).unwrap(); // duplicate ignored
        let db_content = std::fs::read_to_string(&db).unwrap();
        assert_eq!(db_content.trim().lines().count(), 1);
        assert!(db_content.contains(&line));

        // round-trip via deskflow's own parser conventions (fromDbLine):
        let parts: Vec<&str> = line.split(':').collect();
        assert_eq!(parts[0], "v2");
        assert_eq!(parts[1], "sha256");
        assert_eq!(parts[2].len(), 64);
    }

    #[test]
    fn settings_names_mode_correctly() {
        let paths = EnginePaths::new();
        assert_eq!(
            paths.for_mode(Role::Server).settings_file.file_name().unwrap(),
            "deskflow-server.conf"
        );
        assert_eq!(
            paths.for_mode(Role::Client).settings_file.file_name().unwrap(),
            "deskflow-client.conf"
        );
    }
}