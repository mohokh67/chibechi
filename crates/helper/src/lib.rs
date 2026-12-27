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
//! - the macOS reads both make ([`libproc`] for usage and signals,
//!   [`detail`] for Process Detail, [`sockets`] for the socket list): the
//!   app for the user's own Processes, the Helper for Protected Processes;
//! - the read only the Helper makes ([`traffic`], network byte counts).
//!
//! Each end checks the other's code signature on every message
//! ([`PeerRequirement`]), built from the identity in [`config`]. The Helper
//! also gives another user's Process Detail only to an admin (ADR 0008),
//! the socket list of every user (ADR 0006) and its byte counts (ADR 0005)
//! only to an admin, and runs a Process Action only for an admin (ADR 0007).

pub mod config;
pub mod detail;
pub mod libproc;
pub mod protocol;
pub mod server;
pub mod sockets;
pub mod traffic;

mod admin;
mod client;
mod requirement;
mod xpc;

#[cfg(test)]
mod connection_tests;

pub use client::{Client, ClientError};
pub use requirement::{PeerRequirement, RequirementError};
