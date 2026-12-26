//! The Helper's answer to a Process Action, run without XPC. These tests act
//! only on child Processes they start, which this test program may signal
//! without root, so no other Process ever gets a signal.

use std::os::unix::process::ExitStatusExt;
use std::process::Command;

use chibechi_core::{ActionError, ProcessAction};
use chibechi_helper::libproc;
use chibechi_helper::protocol::{ProtocolError, Reply, Request, decode_reply, encode_request};
use chibechi_helper::server::answer;

const ROOT: u32 = 0;
const DAEMON: u32 = 1;
const NOBODY: u32 = 4_294_967_294;

/// A child Process this test starts. Dropping it ends it, even when a test
/// fails half way.
struct Child(std::process::Child);

impl Child {
    fn start() -> Self {
        Self(Command::new("/bin/sleep").arg("60").spawn().unwrap())
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn pid_version(&self) -> u32 {
        *libproc::pid_version(self.pid())
            .available()
            .expect("the child's PID version")
    }

    fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Asks the Helper to run `action` on `pid` with `pid_version`, as the user
/// `caller_uid`, and reads its reply as the app would.
fn ask(pid: u32, pid_version: u32, action: ProcessAction, caller_uid: u32) -> Reply {
    let request = Request::RunAction {
        pid,
        pid_version,
        action,
    };
    decode_reply(&answer(&encode_request(&request), caller_uid), &request).unwrap()
}

#[test]
fn the_helper_runs_a_process_action_for_an_admin_on_exactly_the_process_named() {
    let mut child = Child::start();

    assert_eq!(
        ask(
            child.pid(),
            child.pid_version(),
            ProcessAction::ForceKill,
            ROOT
        ),
        Reply::Action(Ok(()))
    );
    assert_eq!(child.0.wait().unwrap().signal(), Some(libc::SIGKILL));
}

#[test]
fn the_helper_never_reaches_a_process_with_another_pid_version() {
    let mut child = Child::start();

    assert_eq!(
        ask(
            child.pid(),
            child.pid_version() + 1,
            ProcessAction::ForceKill,
            ROOT
        ),
        Reply::Action(Err(ActionError::Ended))
    );
    assert!(child.is_running());
}

#[test]
fn the_helper_refuses_a_process_action_for_a_user_who_is_not_an_admin() {
    let mut child = Child::start();

    for uid in [DAEMON, NOBODY] {
        assert_eq!(
            ask(
                child.pid(),
                child.pid_version(),
                ProcessAction::ForceKill,
                uid
            ),
            Reply::Refused(ProtocolError::NotAdmin { uid })
        );
    }
    assert!(child.is_running());
}

#[test]
fn the_helper_refuses_a_process_action_on_a_critical_process_even_for_root() {
    // The request never reaches a signal: the Helper refuses it as it reads
    // it, whatever PID version it names.
    for pid in [0, 1] {
        assert_eq!(
            ask(pid, 1, ProcessAction::Suspend, ROOT),
            Reply::Refused(ProtocolError::CriticalProcess { pid })
        );
    }
}
