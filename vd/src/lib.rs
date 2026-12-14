//! NEXUS Virtual Desktop.
//!
//! `proto` holds the types shared by NEXUS Hub and the host service: the local control
//! API (Unix socket, JSON lines) and the client protocol spoken with remote devices.
//! Everything else is the host service (`nexus-vd-host`), built with the `host` feature.

pub mod proto;

#[cfg(feature = "host")]
pub mod host;
