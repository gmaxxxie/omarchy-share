//! The `org.freedesktop.impl.portal.RemoteDesktop` D-Bus implementation.

use std::collections::HashMap;
use std::sync::Mutex;

use std::os::fd::FromRawFd;

use zbus::zvariant::{Fd, ObjectPath, Value};

use crate::eis_host::EisHost;
use crate::{DBUS_NAME, DBUS_PATH};

#[derive(Debug, Default)]
struct Session {
    started: bool,
}

/// Server-side portal state keyed by session object path.
pub struct Portal {
    sessions: Mutex<HashMap<String, Session>>,
}

impl Portal {
    pub fn new() -> Portal {
        Portal {
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.RemoteDesktop")]
impl Portal {
    async fn create_session(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: String,
        _options: HashMap<String, Value<'_>>,
    ) -> Result<(u32, HashMap<String, Value<'static>>), zbus::fdo::Error> {
        tracing::debug!("CreateSession {session_handle}");
        self.sessions
            .lock()
            .unwrap()
            .insert(session_handle.to_string(), Session::default());
        Ok((0, HashMap::new())) // response: 0 = success
    }

    async fn select_devices(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: String,
        _options: HashMap<String, Value<'_>>,
    ) -> Result<(u32, HashMap<String, Value<'static>>), zbus::fdo::Error> {
        tracing::debug!("SelectDevices {session_handle}");
        Ok((0, HashMap::new()))
    }

    async fn start(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: String,
        _parent_window: String,
        _options: HashMap<String, Value<'_>>,
    ) -> Result<(u32, HashMap<String, Value<'static>>), zbus::fdo::Error> {
        tracing::debug!("Start {session_handle}");
        if let Some(s) = self.sessions.lock().unwrap().get_mut(&session_handle.to_string()) {
            s.started = true;
        }
        // devices: bitmask (1=pointer, 2=keyboard). We always offer both.
        let mut results = HashMap::new();
        results.insert("devices".into(), Value::U32(3));
        Ok((0, results))
    }

    #[zbus(name = "ConnectToEIS")]
    async fn connect_to_eis(
        &self,
        session_handle: ObjectPath<'_>,
        _app_id: String,
        _options: HashMap<String, Value<'_>>,
    ) -> Result<Fd, zbus::fdo::Error> {
        let (host, app_fd) = EisHost::new()
            .map_err(|e| zbus::fdo::Error::Failed(format!("cannot start EIS host: {e}")))?;
        let key = session_handle.to_string();
        std::thread::Builder::new()
            .name(format!("eis-session-{}", key.split('/').last().unwrap_or("x")))
            .spawn(move || {
                let mut host = host;
                host.run();
            })
            .map_err(|e| zbus::fdo::Error::Failed(format!("spawn EIS loop: {e}")))?;
        self.sessions.lock().unwrap().insert(
            key.clone(),
            Session { started: true },
        );
        tracing::info!("ConnectToEIS for session {key}: app fd {app_fd}");
        let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(app_fd) };
        Ok(Fd::from(owned))
    }

    async fn notify_pointer_motion(
        &self,
        _session_handle: ObjectPath<'_>,
        _options: HashMap<String, Value<'_>>,
        _dx: f64,
        _dy: f64,
    ) -> Result<(), zbus::fdo::Error> {
        Ok(())
    }

    async fn notify_pointer_button(
        &self,
        _session_handle: ObjectPath<'_>,
        _options: HashMap<String, Value<'_>>,
        _button: i32,
        _state: u32,
    ) -> Result<(), zbus::fdo::Error> {
        Ok(())
    }

    async fn notify_keyboard_keycode(
        &self,
        _session_handle: ObjectPath<'_>,
        _options: HashMap<String, Value<'_>>,
        _keycode: i32,
        _state: u32,
    ) -> Result<(), zbus::fdo::Error> {
        Ok(())
    }

    async fn notify_pointer_axis(
        &self,
        _session_handle: ObjectPath<'_>,
        _options: HashMap<String, Value<'_>>,
        _dx: f64,
        _dy: f64,
    ) -> Result<(), zbus::fdo::Error> {
        Ok(())
    }
}

/// Serve the portal interface on the session bus until the process ends.
pub fn serve_until_shutdown() -> zbus::Result<()> {
    pollster::block_on(run_server())
}

async fn run_server() -> zbus::Result<()> {
    let connection = zbus::connection::Builder::session()?
        .name(DBUS_NAME)?
        .serve_at(DBUS_PATH, Portal::new())?
        .build()
        .await?;
    tracing::info!("portal backend online at {DBUS_NAME} {DBUS_PATH}");
    // Keep the zbus executor alive forever; requests are handled on its
    // internal threads.
    let _ = connection;
    std::future::pending::<Result<(), zbus::Error>>().await
}