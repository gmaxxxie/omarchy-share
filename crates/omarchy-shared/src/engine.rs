//! Engine supervision: owns the deskflow-core child process, restarts it
//! with backoff on unexpected exit, and exposes status to the IPC layer.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tracing::{error, info, warn};

use omarchy_share::config::{Config, Role};
use omarchy_share::deskflow::{self, EnginePaths};
use omarchy_share::doctor;
use omarchy_share::{paths, Error, Result};

#[derive(Clone, Debug, Serialize)]
pub struct EngineStatus {
    /// stopped | starting | running | failed
    pub status: String,
    pub pid: Option<u32>,
    pub error: Option<String>,
}

impl Default for EngineStatus {
    fn default() -> Self {
        EngineStatus {
            status: "stopped".into(),
            pid: None,
            error: None,
        }
    }
}

enum Msg {
    Cmd(EngineCmd),
    Shutdown,
}

enum EngineCmd {
    Start,
    Stop,
    Restart,
}

#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<Msg>,
    state: Arc<Mutex<EngineStatus>>,
}

impl EngineHandle {
    pub fn start(&self) -> Result<()> {
        self.tx
            .send(Msg::Cmd(EngineCmd::Start))
            .map_err(|_| Error::Ipc("engine thread gone".into()))?;
        // Give the engine a moment so immediate config errors surface.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let st = self.status();
            if st.status == "failed" {
                return Err(Error::Deskflow(st.error.unwrap_or_else(|| "start failed".into())));
            }
            if st.status == "running" || st.status == "starting" {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        self.tx
            .send(Msg::Cmd(EngineCmd::Stop))
            .map_err(|_| Error::Ipc("engine thread gone".into()))
    }

    pub fn restart(&self) -> Result<()> {
        self.tx
            .send(Msg::Cmd(EngineCmd::Restart))
            .map_err(|_| Error::Ipc("engine thread gone".into()))
    }

    pub fn status(&self) -> EngineStatus {
        self.state.lock().unwrap().clone()
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

/// Spawn the engine supervision thread.
pub fn spawn_engine() -> EngineHandle {
    let (tx, rx) = mpsc::channel::<Msg>();
    let state = Arc::new(Mutex::new(EngineStatus::default()));
    let handle = EngineHandle {
        tx,
        state: state.clone(),
    };
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || engine_loop(rx, state))
        .expect("spawn engine thread");
    handle
}

struct EngineLoop {
    child: Option<std::process::Child>,
    wish_running: bool,
    failed_consecutive: u32,
    next_attempt: Option<Instant>,
    restart_requested: bool,
    state: Arc<Mutex<EngineStatus>>,
}

fn engine_loop(rx: Receiver<Msg>, state: Arc<Mutex<EngineStatus>>) {
    let mut loop_ = EngineLoop {
        child: None,
        wish_running: false,
        failed_consecutive: 0,
        next_attempt: None,
        restart_requested: false,
        state,
    };
    info!("engine supervisor started");
    loop {
        let msg = rx.recv_timeout(Duration::from_millis(400));
        match msg {
            Ok(Msg::Cmd(cmd)) => match cmd {
                EngineCmd::Start => loop_.handle_start(false),
                EngineCmd::Stop => loop_.handle_stop(),
                EngineCmd::Restart => loop_.handle_restart(),
            },
            Ok(Msg::Shutdown) => {
                loop_.handle_shutdown();
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                warn!("ipc channel closed; engine exiting");
                return;
            }
        }
        loop_.pump_child();
    }
}

impl EngineLoop {
    fn set_state(&self, status: &str, pid: Option<u32>, error: Option<String>) {
        let mut s = self.state.lock().unwrap();
        s.status = status.to_string();
        s.pid = pid;
        s.error = error;
    }

    fn handle_start(&mut self, _manual: bool) {
        if self.child.is_some() {
            info!("engine already running");
            return;
        }
        self.wish_running = true;
        self.spawn();
    }

    fn handle_stop(&mut self) {
        self.wish_running = false;
        self.failed_consecutive = 0;
        self.next_attempt = None;
        self.restart_requested = false;
        if let Some(child) = self.child.as_mut() {
            info!("stopping engine (pid {})", child.id());
            let _ = child.kill();
            // exit observed by pump_child
        } else {
            self.set_state("stopped", None, None);
        }
    }

    fn handle_restart(&mut self) {
        self.wish_running = true;
        self.restart_requested = true;
        self.failed_consecutive = 0;
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
        } else {
            self.spawn();
        }
    }

    fn handle_shutdown(&mut self) {
        self.wish_running = false;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.set_state("stopped", None, None);
        info!("engine supervisor stopped");
    }

    /// Reap an exited child and enforce the run wish.
    fn pump_child(&mut self) {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let code = status.code();
                    let pid = child.id();
                    self.child = None;
                    warn!("engine exited (pid {pid}, code {code:?})");
                    if self.restart_requested {
                        self.restart_requested = false;
                        self.set_state("starting", None, None);
                        self.spawn();
                    } else if self.wish_running {
                        self.failed_consecutive += 1;
                        let delay = Duration::from_secs(
                            (2u32 << self.failed_consecutive.min(4)).min(30) as u64,
                        );
                        self.next_attempt = Some(Instant::now() + delay);
                        self.set_state(
                            "failed",
                            None,
                            Some(format!("engine exited with code {code:?}; retrying in {}s", delay.as_secs())),
                        );
                    } else {
                        self.failed_consecutive = 0;
                        self.set_state("stopped", None, None);
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    warn!("try_wait error: {e}");
                }
            }
        } else if self.wish_running && !self.restart_requested {
            if let Some(at) = self.next_attempt {
                if Instant::now() >= at {
                    self.next_attempt = None;
                    self.set_state("starting", None, None);
                    self.spawn();
                }
            }
        }
    }

    /// Generate configuration and start the engine process.
    fn spawn(&mut self) {
        self.set_state("starting", None, None);
        let cfg = match Config::load() {
            Ok(c) => c,
            Err(e) => {
                self.record_failure(format!("cannot load config: {e}"));
                return;
            }
        };
        let paths = EnginePaths::new();
        let addr = match cfg.role {
            Role::Server => {
                let lan = doctor::lan_interface().map(|(_, ip)| ip);
                match deskflow::generate_config(&cfg, &paths, lan.as_deref(), None) {
                    Ok(()) => None,
                    Err(e) => {
                        self.record_failure(format!("config generation failed: {e}"));
                        return;
                    }
                }
            }
            Role::Client => {
                let server = resolve_client_server(&cfg);
                match server {
                    Some(addr) => {
                        match deskflow::generate_config(&cfg, &paths, None, Some(&addr)) {
                            Ok(()) => Some(addr),
                            Err(e) => {
                                self.record_failure(format!("config generation failed: {e}"));
                                return;
                            }
                        }
                    }
                    None => {
                        self.record_failure(
                            "client mode needs a paired server (pair/discover first)".into(),
                        );
                        return;
                    }
                }
            }
        };
        let _ = addr;
        let mut cmd = match deskflow::engine_command(cfg.role, &paths) {
            Ok(c) => c,
            Err(e) => {
                self.record_failure(format!("{e}"));
                return;
            }
        };
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                info!("engine started ({} mode, pid {pid})", cfg.role_label());
                self.failed_consecutive = 0;
                self.child = Some(child);
                self.set_state("running", Some(pid), None);
            }
            Err(e) => {
                self.record_failure(format!("spawn failed: {e}"));
            }
        }
    }

    fn record_failure(&mut self, msg: String) {
        error!("engine failure: {msg}");
        self.child = None;
        if self.wish_running && !self.restart_requested {
            self.failed_consecutive += 1;
            let delay = Duration::from_secs((2u32 << self.failed_consecutive.min(4)).min(30) as u64);
            self.next_attempt = Some(Instant::now() + delay);
            self.set_state("failed", None, Some(format!("{msg}; retrying in {}s", delay.as_secs())));
        } else {
            self.restart_requested = false;
            self.set_state("failed", None, Some(msg));
        }
    }
}

/// Until pairing/discovery lands, resolve the server address from the first
/// trusted device that knows one.
fn resolve_client_server(cfg: &Config) -> Option<String> {
    cfg.trusted_devices
        .iter()
        .find_map(|d| d.last_addr.clone())
}

// Ensure unused-path lint stays quiet for future pairing code.
#[allow(dead_code)]
fn _unused() {
    let _ = paths::socket_path();
}