//! Checks by hand that the installed Helper turns away a program that is not
//! signed as ChiBeChi. This example is signed only ad hoc, by the linker, so
//! the Helper must refuse it.
//!
//! Usage, with the Helper installed and allowed (docs/release-checklist.md):
//! `CHIBECHI_TEAM_ID=<Team ID> cargo run -p chibechi-helper --example unsigned_client`
//!
//! Exits 0 when the Helper turned it away, 1 when the Helper answered it, and
//! 2 when it could not check.

use std::process::ExitCode;

use chibechi_helper::{Client, ClientError};

fn main() -> ExitCode {
    match Client::new().read_usage(&[1]) {
        Ok(_) => {
            eprintln!("FAIL: the Helper answered a program not signed as ChiBeChi.");
            ExitCode::from(1)
        }
        Err(ClientError::Closed) => {
            println!("OK: the Helper turned this program away.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Not checked: {error}.");
            ExitCode::from(2)
        }
    }
}
