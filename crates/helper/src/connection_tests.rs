//! The Helper and the app over real XPC, both inside this test program: the
//! Helper listens on an anonymous listener instead of its launchd service, so
//! nothing is installed. Each test checks what the app gets back.

use std::net::TcpListener;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use chibechi_core::{ActionError, ActionTarget, ProcessAction};

use crate::admin;
use crate::client::{Client, ClientError};
use crate::config::{APP_IDENTIFIER, HELPER_IDENTIFIER};
use crate::libproc;
use crate::protocol::ProtocolError;
use crate::requirement::PeerRequirement;
use crate::server::serve;
use crate::xpc::Connection;

/// A Team ID that never signed this test program.
const OTHER_TEAM: &str = "ABCDE12345";

/// The code-signing requirement this test program meets: its designated
/// requirement, which for the linker's ad hoc signature is its code hash.
fn this_program() -> PeerRequirement {
    let exe = std::env::current_exe().unwrap();
    let output = Command::new("codesign")
        .args(["--display", "--requirements", "-"])
        .arg(&exe)
        .output()
        .expect("codesign runs");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let designated = stdout
        .lines()
        .find_map(|line| line.strip_prefix("# designated => "))
        .unwrap_or_else(|| panic!("no designated requirement in {stdout:?}"));
    PeerRequirement::from_text(designated)
}

/// A Helper in this process that answers callers meeting `requirement`.
fn helper(requirement: PeerRequirement) -> Connection {
    let listener = Connection::anonymous_listener();
    serve(listener.get(), requirement, || {});
    listener
}

#[test]
fn answers_a_caller_that_meets_the_requirement() {
    let helper = helper(this_program());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());
    let own = std::process::id();

    let usages = app.read_usage(&[own]).unwrap();

    let usage = usages[&own].as_ref().expect("own usage is readable");
    assert!(usage.footprint_bytes > 1_000_000);
    assert!(*usage.threads.available().unwrap() >= 1.0);
}

#[test]
fn turns_away_a_caller_not_signed_by_chibechis_team() {
    // This test program is the caller, and it is not signed by any team.
    let helper = helper(PeerRequirement::signed_by(OTHER_TEAM, APP_IDENTIFIER).unwrap());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());

    assert_eq!(
        app.read_usage(&[std::process::id()]),
        Err(ClientError::Closed)
    );
}

#[test]
fn turns_away_every_caller_when_xpc_cannot_read_the_requirement() {
    // XPC ignores a requirement it cannot parse and would let anyone in.
    let helper = helper(PeerRequirement::from_text("not a requirement"));
    let mut app = Client::of(Connection::to_listener(&helper), this_program());

    assert_eq!(
        app.read_usage(&[std::process::id()]),
        Err(ClientError::Closed)
    );
}

#[test]
fn the_app_trusts_no_service_that_is_not_signed_as_the_helper() {
    // This test program is the service, and it is not signed by any team.
    let helper = helper(this_program());
    let mut app = Client::of(
        Connection::to_listener(&helper),
        PeerRequirement::signed_by(OTHER_TEAM, HELPER_IDENTIFIER).unwrap(),
    );

    assert_eq!(
        app.read_usage(&[std::process::id()]),
        Err(ClientError::NotTheHelper)
    );
}

#[test]
fn reads_the_process_detail_of_exactly_the_process_named() {
    let helper = helper(this_program());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());
    let own = std::process::id();
    let version = *libproc::pid_version(own).available().unwrap();

    let detail = app
        .read_detail(own, version)
        .unwrap()
        .expect("this test program runs");

    let arguments = detail.command_line.available().expect("command line");
    assert!(!arguments.is_empty());
    // This test program does not ship with macOS, so macOS gives its
    // environment.
    assert!(detail.environment.available().is_some());
    assert!(!detail.threads.available().expect("threads").is_empty());
    assert!(
        !detail
            .open_files
            .available()
            .expect("open files")
            .is_empty()
    );
    assert!(detail.memory.available().expect("memory").footprint > 1_000_000);
    // Another PID version names another Process: nothing is read for it.
    assert_eq!(app.read_detail(own, version.wrapping_add(1)), Ok(None));
}

#[test]
fn reads_the_socket_list_only_for_a_caller_whose_user_is_an_admin() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let helper = helper(this_program());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());
    // XPC tells the Helper which user runs this test program.
    // SAFETY: geteuid takes nothing and cannot fail.
    let uid = unsafe { libc::geteuid() };

    let result = app.read_sockets();

    if admin::is_admin(uid) {
        let list = result.unwrap().expect("macOS gives the socket list");
        let local = listener.local_addr().unwrap();
        assert!(list.sockets.iter().any(|socket| socket.local == local));
    } else {
        assert_eq!(
            result,
            Err(ClientError::Protocol(ProtocolError::NotYourSockets { uid }))
        );
    }
}

#[test]
fn reads_the_byte_counts_only_for_a_caller_whose_user_is_an_admin() {
    let _listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let helper = helper(this_program());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());
    // XPC tells the Helper which user runs this test program.
    // SAFETY: geteuid takes nothing and cannot fail.
    let uid = unsafe { libc::geteuid() };

    let result = app.read_traffic();

    if admin::is_admin(uid) {
        let list = result.unwrap().expect("macOS gives the byte counts");
        let own = std::process::id();
        assert!(list.sockets.iter().any(|socket| socket.pid == own));
    } else {
        assert_eq!(
            result,
            Err(ClientError::Protocol(ProtocolError::NotYourSockets { uid }))
        );
    }
}

#[test]
fn refuses_a_request_that_breaks_a_rule() {
    let helper = helper(this_program());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());

    assert_eq!(
        app.read_usage(&[1, 1]),
        Err(ClientError::Protocol(ProtocolError::RepeatedPid { pid: 1 }))
    );
}

#[test]
fn runs_a_process_action_only_for_a_caller_whose_user_is_an_admin() {
    // The only Process this test signals is the child it starts.
    let mut child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
    let target = ActionTarget {
        pid: child.id(),
        pid_version: *libproc::pid_version(child.id()).available().unwrap(),
    };
    let helper = helper(this_program());
    let mut app = Client::of(Connection::to_listener(&helper), this_program());
    // XPC tells the Helper which user runs this test program.
    // SAFETY: geteuid takes nothing and cannot fail.
    let uid = unsafe { libc::geteuid() };

    let result = app.run_action(target, ProcessAction::ForceKill);

    if admin::is_admin(uid) {
        assert_eq!(result, Ok(()));
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    } else {
        let refused = ProtocolError::NotAdmin { uid }.to_string();
        assert_eq!(result, Err(ActionError::Helper(refused)));
        assert_eq!(child.try_wait().unwrap(), None, "the child still runs");
        child.kill().unwrap();
        child.wait().unwrap();
    }
}

#[test]
fn a_process_action_needs_the_helper_when_no_helper_answers() {
    let helper = helper(PeerRequirement::from_text("not a requirement"));
    let mut app = Client::of(Connection::to_listener(&helper), this_program());
    // The Helper closes the connection before it reads the request, so the
    // PID is never used.
    let target = ActionTarget {
        pid: 2,
        pid_version: 2,
    };

    assert_eq!(
        app.run_action(target, ProcessAction::Suspend),
        Err(ActionError::NeedsHelper)
    );
}

#[test]
fn the_helper_is_idle_once_its_last_caller_leaves() {
    let (idle, idle_events) = mpsc::channel();
    let listener = Connection::anonymous_listener();
    serve(listener.get(), this_program(), move || {
        let _ = idle.send(());
    });
    let mut app = Client::of(Connection::to_listener(&listener), this_program());

    app.read_usage(&[std::process::id()]).unwrap();
    assert!(
        idle_events.try_recv().is_err(),
        "idle with a caller connected"
    );

    drop(app);
    idle_events
        .recv_timeout(Duration::from_secs(2))
        .expect("idle once the caller left");
}
