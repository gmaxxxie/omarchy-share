//! Omarchy Share — LAN keyboard/mouse sharing control plane.
//!
//! This crate contains the core logic shared by the CLI (`omarchy-share`),
//! the daemon (`omarchy-shared`) and the GUI: configuration, trust store,
//! doctor diagnostics, XDG paths, the Deskflow adapter and the daemon IPC
//! protocol. The Deskflow engine is never embedded; it stays an external
//! runtime dependency that this crate generates configuration for.

pub mod config;
pub mod deskflow;
pub mod doctor;
pub mod error;
pub mod ipc;
pub mod paths;

pub use config::{Config, Role, Topology, TrustedDevice};
pub use error::{Error, Result};

/// Protocol / schema version of this control plane.
pub const SCHEMA_VERSION: u32 = 1;

/// Version of the Omarchy Share project itself.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");