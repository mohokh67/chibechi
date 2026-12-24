//! The Helper (ADR 0002): an optional launch daemon, installed with admin
//! approval, that reads Protected Process data as root for the ChiBeChi app.
//!
//! This library holds both ends of the XPC connection, so they share one
//! message format and one idea of who to trust:
//!
//! - the Helper's side, [`server::run`], which the `chibechi-helper` binary
//!   runs;
//! - the app's side, [`Client`];
//! - the libproc reads both make ([`libproc`] for usage, [`detail`] for
//!   Process Detail): the app for the user's own Processes, the Helper for
//!   Protected Processes.
//!
//! Each end checks the other's code signature on every message
//! ([`PeerRequirement`]), built from the identity in [`config`].

pub mod config;
pub mod detail;
pub mod libproc;
pub mod protocol;
pub mod server;

mod client;
mod requirement;
mod xpc;

#[cfg(test)]
mod connection_tests;

pub use client::{Client, ClientError};
pub use requirement::{PeerRequirement, RequirementError};
