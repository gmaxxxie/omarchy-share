//! `omarchy-shared` — the daemon.
//!
//! Runs as a user systemd service under `graphical-session.target`, owns the
//! engine supervision, and serves the CLI/GUI over a unix socket.

mod engine;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use omarchy_share::config::{Config, Role};
use omarchy_share::doctor;
use omarchy_share::ipc::{self, Request, Response};
use omarchy_share::{paths, Error, Result, VERSION};

use engine::EngineHandle;

fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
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

    // Single instance: probe an existing socket; remove it only if dead.
    let sock_path = paths::socket_path();
    if sock_path.exists() {
        if let Ok(stream) = UnixStream::connect(&sock_path) {
            let _ = stream;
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

    install_signal_handlers(engine.clone(), running.clone());

    // Auto-start the engine with the daemon (login-time sharing per spec).
    if let Err(e) = engine.start() {
        warn!("engine auto-start failed: {e}");
    }

    info!("listening on {}", sock_path.display());
    while running.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let engine = engine.clone();
                std::thread::spawn(move || handle_connection(stream, engine));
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

    // graceful shutdown
    engine.shutdown();
    let _ = std::fs::remove_file(&sock_path);
    let _ = std::fs::remove_file(paths::pid_file());
    info!("daemon stopped");
    Ok(())
}

fn install_signal_handlers(engine: EngineHandle, running: Arc<AtomicBool>) {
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
        }
    });
}

fn handle_connection(stream: UnixStream, engine: EngineHandle) {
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
        let resp = dispatch(&req, &engine);
        let bytes = ipc::encode_response(&resp).unwrap_or_default();
        if let Err(e) = writer.write_all(&bytes) {
            warn!("write failed: {e}");
            return;
        }
        let _ = writer.flush();
    }
}

fn dispatch(req: &Request, engine: &EngineHandle) -> Response {
    let id = req.id;
    match req.method.as_str() {
        "status" => Response::ok(id, status_value(engine)),
        "get_config" => match Config::load() {
            Ok(cfg) => Response::ok(id, config_value(&cfg)),
            Err(e) => Response::err(id, e.to_string()),
        },
        "set_role" => handle_set_role(id, req, engine),
        "set_clipboard" => handle_set_clipboard(id, req),
        "remove_device" => handle_remove_device(id, req),
        "start" => match engine.start() {
            Ok(()) => Response::ok(id, json!({ "started": true })),
            Err(e) => Response::err(id, e.to_string()),
        },
        "stop" => {
            if let Err(e) = engine.stop() {
                return Response::err(id, e.to_string());
            }
            Response::ok(id, json!({ "stopped": true }))
        }
        "restart" => match engine.restart() {
            Ok(()) => Response::ok(id, json!({ "restarted": true })),
            Err(e) => Response::err(id, e.to_string()),
        },
        "doctor" => {
            let engine_json = serde_json::to_string(&engine.status()).unwrap_or_default();
            let report = doctor::run(None, Some(&engine_json));
            Response::ok(id, serde_json::to_value(report).unwrap_or_default())
        }
        "version" => Response::ok(id, json!({ "version": VERSION })),
        other => Response::err(id, format!("unknown method {other}")),
    }
}

fn status_value(engine: &EngineHandle) -> serde_json::Value {
    let cfg = Config::load().ok();
    let eng = engine.status();
    json!({
        "version": VERSION,
        "role": cfg.as_ref().map(|c| c.role_label()).unwrap_or("unknown"),
        "identity": cfg.as_ref().map(|c| format!("{} ({})", c.identity.name, c.identity.id)).unwrap_or_default(),
        "clipboard_enabled": cfg.as_ref().map(|c| c.clipboard.enabled).unwrap_or(false),
        "trusted_count": cfg.as_ref().map(|c| c.trusted_devices.len()).unwrap_or(0),
        "control_port": cfg.as_ref().map(|c| c.service.ctrl_port).unwrap_or(0),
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

fn handle_set_role(id: u64, req: &Request, engine: &EngineHandle) -> Response {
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
    // Stop the old role's engine before switching.
    if let Err(e) = engine.stop() {
        return Response::err(id, e.to_string());
    }
    let prev = match cfg.set_role(role) {
        Ok(p) => p,
        Err(e) => return Response::err(id, e.to_string()),
    };
    // Start the new role's engine; failures surface in status/doctor.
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
    let enabled = req.params.get("enabled").and_then(|v| v.as_bool());
    let Some(enabled) = enabled else {
        return Response::err(id, "param enabled (bool) required");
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