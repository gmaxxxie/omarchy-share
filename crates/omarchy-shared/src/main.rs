//! `omarchy-shared` — the daemon.
//!
//! User systemd service under `graphical-session.target`. Owns engine
//! supervision, LAN discovery (announce + browse), the TLS control channel
//! with the pairing state machine, and serves CLI/GUI over a unix socket.

mod engine;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use tracing::{debug, error, info, warn};

use omarchy_share::config::{Config, Role, TrustedDevice};
use omarchy_share::control::{self, HelloDecision, Message, PairingStore};
use omarchy_share::discovery::{BrowseLine, BrowseTable};
use omarchy_share::ipc::{self, Request, Response};
use omarchy_share::tls;
use omarchy_share::{doctor, paths, Error, Result, VERSION};

use engine::EngineHandle;

const PAIR_AWAIT_TIMEOUT: Duration = Duration::from_secs(300);

struct Shared {
    browse: BrowseTable,
    pairing: PairingStore,
    /// Server side: device_id → channel that can push the approval result to
    /// the still-open TLS session of that device.
    approval_channels: HashMap<String, Sender<Message>>,
    /// Announce role changes to the mDNS announcer thread.
    announce_tx: Sender<AnnounceCmd>,
}

enum AnnounceCmd {
    SetRole(Role),
    Shutdown,
}

fn main() {
    omarchy_share::init_crypto();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    if let Err(e) = run_daemon() {
        error!("fatal: {e}");
        std::process::exit(1);
    }
}

fn run_daemon() -> Result<()> {
    let cfg = match Config::load_or_create() {
        Ok(c) => c,
        Err(e) => {
            return Err(Error::Config(format!(
                "invalid config at {}: {e} — fix it or delete it and rerun (omarchy-share set-role)",
                paths::config_file().display()
            )));
        }
    };
    info!(
        "omarchy-shared {} starting (role={}, name={})",
        VERSION,
        cfg.role_label(),
        cfg.identity.name
    );

    paths::ensure(true)?;

    // single instance
    let sock_path = paths::socket_path();
    if sock_path.exists() {
        if UnixStream::connect(&sock_path).is_ok() {
            return Err(Error::Ipc("daemon already running".into()));
        }
        info!("removing stale socket {}", sock_path.display());
        let _ = std::fs::remove_file(&sock_path);
    }
    let listener = UnixListener::bind(&sock_path)?;
    let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
    let _ = std::fs::write(paths::pid_file(), std::process::id().to_string());

    let engine = engine::spawn_engine();
    let running = Arc::new(AtomicBool::new(true));

    let (announce_tx, announce_rx) = mpsc::channel::<AnnounceCmd>();
    let announce_tx_shutdown = announce_tx.clone();
    let shared = Arc::new(Mutex::new(Shared {
        browse: BrowseTable::new(),
        pairing: PairingStore::new(&cfg, Duration::from_secs(120)),
        approval_channels: HashMap::new(),
        announce_tx,
    }));

    start_discovery(
        shared.clone(),
        announce_rx,
        cfg.role,
        cfg.identity.name.clone(),
        cfg.identity.id.clone(),
        cfg.service.ctrl_port,
        cfg.deskflow.port,
    );
    start_control_listener(shared.clone(), cfg.service.ctrl_port);

    install_signal_handlers(engine.clone(), running.clone(), shared.clone());

    if let Err(e) = engine.start() {
        warn!("engine auto-start failed: {e}");
    }

    info!("listening on {}", sock_path.display());
    while running.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let engine = engine.clone();
                let shared = shared.clone();
                std::thread::spawn(move || handle_connection(stream, engine, shared));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                warn!("accept failed: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    engine.shutdown();
    let _ = announce_tx_shutdown.send(AnnounceCmd::Shutdown);
    let _ = std::fs::remove_file(&sock_path);
    let _ = std::fs::remove_file(paths::pid_file());
    info!("daemon stopped");
    Ok(())
}

fn install_signal_handlers(
    engine: EngineHandle,
    running: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
) {
    std::thread::spawn(move || {
        use signal_hook::consts::signal::{SIGINT, SIGTERM};
        let mut signals = match signal_hook::iterator::Signals::new([SIGTERM, SIGINT]) {
            Ok(s) => s,
            Err(e) => {
                warn!("cannot install signal handlers: {e}");
                return;
            }
        };
        if let Some(sig) = signals.forever().next() {
            info!("received signal {sig}; shutting down");
            running.store(false, Ordering::SeqCst);
            engine.shutdown();
            if let Ok(s) = shared.lock() {
                let _ = s.announce_tx.send(AnnounceCmd::Shutdown);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// discovery
// ---------------------------------------------------------------------------

fn start_discovery(
    shared: Arc<Mutex<Shared>>,
    announce_rx: mpsc::Receiver<AnnounceCmd>,
    initial_role: Role,
    name: String,
    id: String,
    ctrl_port: u16,
    df_port: u16,
) {
    // mDNS announce (supervised avahi-publish; restarts on role change)
    std::thread::spawn(move || {
        let mut role = initial_role;
        let mut child = announce(role, &name, &id, ctrl_port, df_port);
        loop {
            match announce_rx.recv_timeout(Duration::from_millis(300)) {
                Ok(AnnounceCmd::SetRole(new)) if new != role => {
                    role = new;
                    if let Some(mut c) = child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    child = announce(role, &name, &id, ctrl_port, df_port);
                }
                Ok(AnnounceCmd::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(mut c) = child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    return;
                }
                _ => {}
            }
        }
    });

    // mDNS browse (always on); events land in the shared table.
    let (browse_tx, browse_rx) = mpsc::channel::<BrowseLine>();
    let shared_b = shared.clone();
    std::thread::spawn(move || {
        match omarchy_share::discovery::spawn_browse(browse_tx) {
            Ok(child) => {
                info!("mDNS browse up (avahi-browse pid {})", child.id());
                std::thread::spawn(move || {
                    let mut child = child;
                    let _ = child.wait();
                });
            }
            Err(e) => warn!("mDNS browse failed to start: {e}"),
        }
        // Keep consuming queued lines (even if the child exited).
        loop {
            match browse_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(line) => {
                    let changed = {
                        let mut g = shared_b.lock().unwrap();
                        g.browse.apply(line)
                    };
                    if changed {
                        debug!("browse table updated");
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });
}

fn announce(
    role: Role,
    name: &str,
    id: &str,
    ctrl_port: u16,
    df_port: u16,
) -> Option<std::process::Child> {
    let role_s = match role {
        Role::Server => "server",
        Role::Client => "client",
    };
    match omarchy_share::discovery::spawn_announce(name, role_s, id, ctrl_port, df_port) {
        Ok(child) => {
            info!("mDNS announce up (role={role_s}, name={name})");
            Some(child)
        }
        Err(e) => {
            warn!("mDNS announce failed: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// control channel (TLS) — pairing
// ---------------------------------------------------------------------------

fn start_control_listener(shared: Arc<Mutex<Shared>>, ctrl_port: u16) {
    std::thread::spawn(move || {
        let (cert, key) = match tls::load_or_generate_identity("omarchy-share") {
            Ok(v) => v,
            Err(e) => {
                error!("cannot load identity cert: {e}; control channel disabled");
                return;
            }
        };
        let config = match tls::server_tls_config(cert, key) {
            Ok(c) => c,
            Err(e) => {
                error!("cannot build TLS config: {e}; control channel disabled");
                return;
            }
        };

        let bind_addr = doctor::lan_interface()
            .map(|(_, ip)| format!("{ip}:{ctrl_port}"))
            .unwrap_or_else(|| format!("0.0.0.0:{ctrl_port}"));
        let listener = match TcpListener::bind(&bind_addr) {
            Ok(l) => l,
            Err(e) => {
                warn!("could not bind {bind_addr}: {e}; falling back to 0.0.0.0");
                match TcpListener::bind(format!("0.0.0.0:{ctrl_port}")) {
                    Ok(l) => l,
                    Err(e2) => {
                        error!("cannot bind control channel on 0.0.0.0:{ctrl_port}: {e2}");
                        return;
                    }
                }
            }
        };
        info!("control channel listening on {}", listener.local_addr().unwrap());
        for stream in listener.incoming() {
            let Ok(tcp) = stream else {
                continue;
            };
            let config = config.clone();
            let peer_ip = tcp
                .peer_addr()
                .map(|a| a.ip().to_string())
                .unwrap_or_else(|_| "unknown".into());
            let shared = shared.clone();
            std::thread::spawn(move || {
                if let Err(e) = handle_control_session(tcp, &config, peer_ip, shared) {
                    let m = e.to_string();
                    if m.contains("timed out") || m == "read: " {
                        debug!("control session ended: {m}");
                    } else {
                        warn!("control session error: {m}");
                    }
                }
            });
        }
    });
}

fn handle_control_session(
    tcp: std::net::TcpStream,
    config: &Arc<rustls::ServerConfig>,
    peer_ip: String,
    shared: Arc<Mutex<Shared>>,
) -> Result<()> {
    let mut channel = tls::server_accept(tcp, config, Duration::from_secs(15))?;

    // First message must be Hello.
    let hello = match channel.read_line() {
        Ok(Some(l)) => omarchy_share::control::decode(&l),
        Ok(None) => return Ok(()),
        Err(e) => return Err(Error::Ipc(format!("read: {e}"))),
    }?;
    let Message::Hello {
        protocol_version,
        device_id,
        device_name,
        fingerprint,
    } = hello
    else {
        return Err(Error::Ipc("first message is not Hello".into()));
    };
    let (did, dname, dfp) = (device_id.clone(), device_name.clone(), fingerprint.clone());
    if protocol_version != control::CONTROL_PROTOCOL_VERSION {
        channel.write_line(&encode(&Message::PairRejected {
            reason: format!(
                "protocol version {protocol_version} unsupported (need {}); update Omarchy Share",
                control::CONTROL_PROTOCOL_VERSION
            ),
        }))?;
        return Ok(());
    }

    // Evaluate pairing state.
    let decision = {
        let mut g = shared.lock().unwrap();
        g.pairing.purge_expired();
        g.pairing.on_hello(
            &Message::Hello {
                protocol_version,
                device_id: did,
                device_name: dname,
                fingerprint: dfp,
            },
            &peer_ip,
        )
    };

    match decision {
        HelloDecision::Trusted => {
            let mut cfg = Config::load().unwrap_or_default();
            update_last_addr(&mut cfg, &device_id, &peer_ip);
            let (cert, _) = tls::load_or_generate_identity("omarchy-share")?;
            let my_fp = tls::fingerprint_of(cert.as_ref());
            channel.write_line(&encode(&Message::Welcome {
                protocol_version: control::CONTROL_PROTOCOL_VERSION,
                server_id: cfg.identity.id.clone(),
                server_name: cfg.identity.name.clone(),
                fingerprint: my_fp,
            }))?;
            info!("accepted trusted device {device_name} ({device_id})");
            // Idle session: keep it for future clipboard sync (P5); drop on
            // socket timeout is fine (client reconnects).
            loop {
                match channel.read_line() {
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => return Ok(()),
                }
            }
        }
        HelloDecision::FingerprintMismatch => {
            warn!("fingerprint mismatch from {device_id}; refusing");
            channel.write_line(&encode(&Message::PairRejected {
                reason: "fingerprint mismatch — remove and re-pair on the server".into(),
            }))?;
            Ok(())
        }
        HelloDecision::Pending { pair_id } => {
            info!("pairing request from {device_name} ({device_id}) — pending {pair_id}");
            channel.write_line(&encode(&Message::PairRequested { pair_id }))?;
            // Register a channel so `pair approve` can push the result.
            let (tx, rx) = mpsc::channel::<Message>();
            {
                let mut g = shared.lock().unwrap();
                g.approval_channels.insert(device_id.clone(), tx);
            }
            // Wait for approval/rejection or session end.
            loop {
                let msg = match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                };
                channel.write_line(&encode(&msg))?;
                return Ok(());
            }
        }
    }
}

fn encode(msg: &Message) -> String {
    let mut line = String::from_utf8(control::encode(msg).unwrap_or_default())
        .unwrap_or_default();
    line.pop(); // trailing newline
    line
}

fn update_last_addr(cfg: &mut Config, device_id: &str, addr: &str) {
    if let Some(d) = cfg.trusted_devices.iter_mut().find(|d| d.id == device_id) {
        d.last_addr = Some(addr.to_string());
        if cfg.save().is_err() {
            warn!("failed to persist last_addr");
        }
    }
}

// ---------------------------------------------------------------------------
// IPC
// ---------------------------------------------------------------------------

fn handle_connection(stream: UnixStream, engine: EngineHandle, shared: Arc<Mutex<Shared>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(e) => {
            warn!("stream clone failed: {e}");
            return;
        }
    };
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => {
                let bytes = ipc::encode_response(&Response::err(0, format!("bad request: {e}")))
                    .unwrap_or_default();
                let _ = writer.write_all(&bytes);
                continue;
            }
        };
        let resp = dispatch(&req, &engine, &shared);
        let bytes = ipc::encode_response(&resp).unwrap_or_default();
        if let Err(e) = writer.write_all(&bytes) {
            warn!("write failed: {e}");
            return;
        }
        let _ = writer.flush();
    }
}

fn dispatch(req: &Request, engine: &EngineHandle, shared: &Arc<Mutex<Shared>>) -> Response {
    let id = req.id;
    match req.method.as_str() {
        "status" => Response::ok(id, status_value(engine, shared)),
        "get_config" => match Config::load() {
            Ok(cfg) => Response::ok(id, config_value(&cfg)),
            Err(e) => Response::err(id, e.to_string()),
        },
        "set_role" => handle_set_role(id, req, engine, shared),
        "set_clipboard" => handle_set_clipboard(id, req),
        "remove_device" => handle_remove_device(id, req),
        "browse_list" => Response::ok(id, browse_value(shared)),
        "pair_list" => Response::ok(id, pair_list_value(shared)),
        "pair_connect" => handle_pair_connect(id, req, shared),
        "pair_approve" => handle_pair_approve(id, req, shared),
        "pair_reject" => handle_pair_reject(id, req, shared),
        "start" | "stop" | "restart" => Response::ok(id, engine_cmd(&req.method, engine).into()),
        "doctor" => {
            let engine_json = serde_json::to_string(&engine.status()).unwrap_or_default();
            let report = doctor::run(None, Some(&engine_json));
            Response::ok(id, serde_json::to_value(report).unwrap_or_default())
        }
        "version" => Response::ok(id, json!({ "version": VERSION })),
        other => Response::err(id, format!("unknown method {other}")),
    }
}

fn engine_cmd(method: &str, engine: &EngineHandle) -> serde_json::Value {
    let result = match method {
        "start" => engine.start().map(|_| json!({ "started": true })),
        "stop" => engine.stop().map(|_| json!({ "stopped": true })),
        _ => engine.restart().map(|_| json!({ "restarted": true })),
    };
    match result {
        Ok(v) => v,
        Err(e) => json!({ "error": e.to_string() }),
    }
}

fn status_value(engine: &EngineHandle, shared: &Arc<Mutex<Shared>>) -> serde_json::Value {
    let cfg = Config::load().ok();
    let eng = engine.status();
    let g = shared.lock().unwrap();
    json!({
        "version": VERSION,
        "role": cfg.as_ref().map(|c| c.role_label()).unwrap_or("unknown"),
        "identity": cfg.as_ref().map(|c| format!("{} ({})", c.identity.name, c.identity.id)).unwrap_or_default(),
        "clipboard_enabled": cfg.as_ref().map(|c| c.clipboard.enabled).unwrap_or(false),
        "trusted_count": cfg.as_ref().map(|c| c.trusted_devices.len()).unwrap_or(0),
        "control_port": cfg.as_ref().map(|c| c.service.ctrl_port).unwrap_or(0),
        "discovered": g.browse.services().len(),
        "pending_pairs": g.pairing.pending_count(),
        "engine": json!({
            "status": eng.status,
            "pid": eng.pid,
            "error": eng.error,
        }),
    })
}

fn config_value(cfg: &Config) -> serde_json::Value {
    json!({
        "schema_version": cfg.schema_version,
        "role": cfg.role_label(),
        "identity": { "name": cfg.identity.name, "id": cfg.identity.id },
        "service": { "ctrl_port": cfg.service.ctrl_port, "bind_interface": cfg.service.bind_interface },
        "deskflow": { "port": cfg.deskflow.port, "tls": cfg.deskflow.tls },
        "clipboard": { "enabled": cfg.clipboard.enabled },
        "trusted_devices": cfg.trusted_devices,
    })
}

fn browse_value(shared: &Arc<Mutex<Shared>>) -> serde_json::Value {
    let services = shared.lock().unwrap().browse.services();
    let arr: Vec<serde_json::Value> = services
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "role": s.role,
                "id": s.id,
                "addr": s.addr.map(|a| a.to_string()),
                "port": s.port,
                "iface": s.iface,
            })
        })
        .collect();
    json!({ "services": arr })
}

fn pair_list_value(shared: &Arc<Mutex<Shared>>) -> serde_json::Value {
    let g = shared.lock().unwrap();
    let pending: Vec<serde_json::Value> = g
        .pairing
        .pending_pairs()
        .into_iter()
        .map(|(pair_id, p)| {
            json!({
                "pair_id": pair_id,
                "device_id": p.device_id,
                "device_name": p.device_name,
                "addr": p.addr,
            })
        })
        .collect();
    json!({
        "pending": pending,
        "pending_count": g.pairing.pending_count(),
        "trusted_count": g.pairing.server_trusted.len(),
    })
}

fn handle_pair_connect(id: u64, req: &Request, shared: &Arc<Mutex<Shared>>) -> Response {
    let name = req.params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let addr = req.params.get("addr").and_then(|v| v.as_str()).unwrap_or("");
    let target = shared.lock().unwrap().browse.services();
    let (host, port) = if !addr.is_empty() {
        (addr.to_string(), 24_881)
    } else if let Some(s) = target.iter().find(|s| s.name == name || s.id.as_deref() == Some(name)) {
        let p = if s.port != 0 { s.port } else { 24_881 };
        match s.addr {
            Some(a) => (a.to_string(), p),
            None => return Response::err(id, format!("no address for {}", s.name)),
        }
    } else {
        return Response::err(
            id,
            "no such discovered server (try: omarchy-share browse)",
        );
    };

    let shared = shared.clone();
    let host_out = host.clone();
    std::thread::spawn(move || {
        if let Err(e) = client_pair_flow(&host, port, shared) {
            warn!("pair connect to {host}:{port} failed: {e}");
        }
    });
    Response::ok(id, json!({ "connecting": true, "addr": host_out, "port": port }))
}

/// Client-side pairing flow, run in its own thread; blocks until the server
/// approves or rejects (bounded by the socket timeout).
fn client_pair_flow(host: &str, port: u16, shared: Arc<Mutex<Shared>>) -> Result<()> {
    let cfg = Config::load()?;
    let (cert, _) = tls::load_or_generate_identity(&cfg.identity.name)?;
    let my_fp = tls::fingerprint_of(cert.as_ref());
    let mut channel = tls::client_connect(host, port, PAIR_AWAIT_TIMEOUT)?;

    channel.write_line(&encode(&Message::Hello {
        protocol_version: control::CONTROL_PROTOCOL_VERSION,
        device_id: cfg.identity.id.clone(),
        device_name: cfg.identity.name.clone(),
        fingerprint: my_fp,
    }))?;

    loop {
        let line = channel
            .read_line()?
            .ok_or_else(|| Error::Ipc("server closed the pairing session".into()))?;
        match control::decode(&line)? {
            Message::Welcome {
                server_id,
                server_name,
                fingerprint,
                ..
            } => {
                info!("paired with {server_name} ({server_id})");
                let mut cfg = Config::load()?;
                let mut g = shared.lock().unwrap();
                g.pairing.record_remote(
                    &mut cfg,
                    TrustedDevice {
                        id: server_id.clone(),
                        name: server_name.clone(),
                        fingerprint: Some(fingerprint),
                        last_addr: Some(host.to_string()),
                        paired_at: Some(now_iso()),
                        topology: None,
                    },
                )?;
                drop(g);
                restart_engine_for_client(&cfg);
                info!("engine reconnected for client role");
                return Ok(());
            }
            Message::PairRequested { .. } => {
                info!("pairing pending — approval required on the server");
            }
            Message::PairApproved {
                server_id,
                server_name,
                fingerprint,
            } => {
                info!("pairing approved by {server_name} ({server_id})");
                let mut cfg = Config::load()?;
                let mut g = shared.lock().unwrap();
                g.pairing.record_remote(
                    &mut cfg,
                    TrustedDevice {
                        id: server_id.clone(),
                        name: server_name.clone(),
                        fingerprint: Some(fingerprint),
                        last_addr: Some(host.to_string()),
                        paired_at: Some(now_iso()),
                        topology: None,
                    },
                )?;
                drop(g);
                restart_engine_for_client(&cfg);
                return Ok(());
            }
            Message::PairRejected { reason } => {
                return Err(Error::Ipc(format!("pairing rejected: {reason}")));
            }
            other => {
                debug!("ignoring control message during pairing: {other:?}");
            }
        }
    }
}

fn restart_engine_for_client(_cfg: &Config) {
    // The caller (daemon IPC layer) holds an EngineHandle; since this flow
    // runs in a thread without it, we re-request via the unix socket.
    let _ = ipc::request("restart", json!({}), Duration::from_secs(5));
}

fn handle_pair_approve(id: u64, req: &Request, shared: &Arc<Mutex<Shared>>) -> Response {
    let Some(pair_id) = req.params.get("pair_id").and_then(|v| v.as_str()) else {
        return Response::err(id, "param pair_id required");
    };
    let mut cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return Response::err(id, e.to_string()),
    };
    let mut g = shared.lock().unwrap();
    let my_name = cfg.identity.name.clone();
    let device = match g.pairing.approve(pair_id, &mut cfg, &my_name) {
        Ok(d) => d,
        Err(e) => return Response::err(id, e.to_string()),
    };
    info!(
        "approved pairing with {} ({})",
        device.name,
        device.last_addr.clone().unwrap_or_default()
    );
    if let Some(tx) = g.approval_channels.remove(&device.id) {
        let _ = tx.send(Message::PairApproved {
            server_id: cfg.identity.id.clone(),
            server_name: cfg.identity.name.clone(),
            fingerprint: device.fingerprint.clone().unwrap_or_default(),
        });
        Response::ok(id, json!({ "approved": true, "device": device.id }))
    } else {
        Response::ok(
            id,
            json!({ "approved": true, "device": device.id, "note": "device offline; it pairs on next connect" }),
        )
    }
}

fn handle_pair_reject(id: u64, req: &Request, shared: &Arc<Mutex<Shared>>) -> Response {
    let Some(pair_id) = req.params.get("pair_id").and_then(|v| v.as_str()) else {
        return Response::err(id, "param pair_id required");
    };
    let mut g = shared.lock().unwrap();
    let device_id = g
        .pairing
        .pending_pairs()
        .into_iter()
        .find(|(pid, _)| pid == pair_id)
        .map(|(_, p)| p.device_id);
    match g.pairing.reject(pair_id) {
        Ok(()) => {
            if let Some(dev) = device_id {
                if let Some(tx) = g.approval_channels.remove(&dev) {
                    let _ = tx.send(Message::PairRejected {
                        reason: "rejected by the server user".into(),
                    });
                }
            }
            Response::ok(id, json!({ "rejected": true }))
        }
        Err(e) => Response::err(id, e.to_string()),
    }
}

fn handle_set_role(id: u64, req: &Request, engine: &EngineHandle, shared: &Arc<Mutex<Shared>>) -> Response {
    let role = match req.params.get("role").and_then(|r| r.as_str()) {
        Some("server") => Role::Server,
        Some("client") => Role::Client,
        _ => return Response::err(id, "param role must be \"server\" or \"client\""),
    };
    let mut cfg = match Config::load_or_create() {
        Ok(c) => c,
        Err(e) => return Response::err(id, e.to_string()),
    };
    if cfg.role == role {
        return Response::ok(id, json!({ "role": cfg.role_label(), "unchanged": true }));
    }
    if let Err(e) = engine.stop() {
        return Response::err(id, e.to_string());
    }
    let prev = match cfg.set_role(role) {
        Ok(p) => p,
        Err(e) => return Response::err(id, e.to_string()),
    };
    let _ = shared.lock().unwrap().announce_tx.send(AnnounceCmd::SetRole(role));
    let _ = engine.start();
    Response::ok(
        id,
        json!({
            "role": match role { Role::Server => "server", Role::Client => "client" },
            "previous": match prev { Role::Server => "server", Role::Client => "client" },
        }),
    )
}

fn handle_set_clipboard(id: u64, req: &Request) -> Response {
    let enabled = match req.params.get("enabled").and_then(|v| v.as_bool()) {
        Some(b) => b,
        None => return Response::err(id, "param enabled (bool) required"),
    };
    let mut cfg = match Config::load_or_create() {
        Ok(c) => c,
        Err(e) => return Response::err(id, e.to_string()),
    };
    cfg.clipboard.enabled = enabled;
    if let Err(e) = cfg.save() {
        return Response::err(id, e.to_string());
    }
    Response::ok(id, json!({ "clipboard_enabled": enabled }))
}

fn handle_remove_device(id: u64, req: &Request) -> Response {
    let device_id = match req.params.get("id").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => return Response::err(id, "param id required"),
    };
    let mut cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return Response::err(id, e.to_string()),
    };
    match cfg.remove_trusted(&device_id) {
        Ok(true) => Response::ok(id, json!({ "removed": true })),
        Ok(false) => Response::err(id, format!("no trusted device with id {device_id}")),
        Err(e) => Response::err(id, e.to_string()),
    }
}

fn now_iso() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default()
}