//! The Helper (ADR 0002): an optional launch daemon, installed with admin
//! approval, that reads Protected Process data and runs Process Actions on
//! Protected Processes as root for the ChiBeChi app.
//!
//! This library holds both ends of the XPC connection, so they share one
//! message format and one idea of who to trust:
//!
//! - the Helper's side, [`server::run`], which the `chibechi-helper` binary
//!   runs;
//! - the app's side, [`Client`];
//! - the libproc calls both make ([`libproc`] for usage and signals,
//!   [`detail`] for Process Detail): the app for the user's own Processes,
//!   the Helper for Protected Processes.
//!
//! Each end checks the other's code signature on every message
//! ([`PeerRequirement`]), built from the identity in [`config`]. The Helper
//! also gives another user's Process Detail only to an admin (ADR 0006), and
//! runs a Process Action only for an admin (ADR 0007).

pub mod config;
pub mod detail;
pub mod libproc;
pub mod protocol;
pub mod server;

mod admin;
mod client;
mod requirement;
mod xpc;

#[cfg(test)]
mod connection_tests;

pub use client::{Client, ClientError};
pub use requirement::{PeerRequirement, RequirementError};
