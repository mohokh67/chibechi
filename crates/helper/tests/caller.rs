//! Who may read the Process Detail of whose Process through the Helper: the
//! environment of another user's Process can hold that user's passwords and
//! keys, and any user of the Mac can run ChiBeChi. Who may read the socket
//! list of every user, which shows where each user's Processes connect.

use std::process::Command;

use chibechi_helper::server::{may_read_detail, may_read_sockets};

const ROOT: libc::uid_t = 0;
/// The user `nobody`, who is no admin.
const NOBODY: libc::uid_t = 4_294_967_294;

fn this_user() -> libc::uid_t {
    // SAFETY: no preconditions.
    unsafe { libc::geteuid() }
}

/// Whether this user is an admin, as the `id` tool of macOS says.
fn this_user_is_admin() -> bool {
    let output = Command::new("id").arg("-Gn").output().expect("id runs");
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .any(|group| group == "admin")
}

#[test]
fn every_caller_may_read_the_process_detail_of_its_own_processes() {
    assert!(may_read_detail(NOBODY, NOBODY));
    assert!(may_read_detail(this_user(), this_user()));
}

#[test]
fn root_may_read_the_process_detail_of_every_process() {
    assert!(may_read_detail(ROOT, NOBODY));
    assert!(may_read_detail(ROOT, this_user()));
}

#[test]
fn only_an_admin_may_read_the_process_detail_of_another_users_process() {
    assert!(!may_read_detail(NOBODY, ROOT));
    assert!(!may_read_detail(NOBODY, this_user()));
    assert_eq!(may_read_detail(this_user(), ROOT), this_user_is_admin());
}

#[test]
fn only_root_and_admins_may_read_the_socket_list_of_every_user() {
    assert!(may_read_sockets(ROOT));
    assert!(!may_read_sockets(NOBODY));
    assert_eq!(may_read_sockets(this_user()), this_user_is_admin());
}
