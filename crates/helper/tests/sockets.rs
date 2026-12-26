//! The socket list the Helper reads as root, read here as this user: the
//! same code then gives this user's own sockets, so no test needs root,
//! XPC or an installed Helper. Each test reads only sockets it opens.

use std::net::{TcpListener, UdpSocket};

use chibechi_core::{Protocol, TcpState};
use chibechi_helper::libproc::pid_version;
use chibechi_helper::protocol::{ProtocolError, Reply, Request, decode_reply, encode_request};
use chibechi_helper::server::answer;
use chibechi_helper::sockets::{Found, read_sockets};

const ROOT: u32 = 0;
const DAEMON: u32 = 1;
const NOBODY: u32 = 4_294_967_294;

/// The socket of `listener` in `sockets`.
fn listening_socket_of(listener: &TcpListener, sockets: &[Found]) -> Found {
    let local = listener.local_addr().unwrap();
    sockets
        .iter()
        .find(|socket| socket.local == local && socket.protocol == Protocol::Tcp(TcpState::Listen))
        .cloned()
        .unwrap_or_else(|| panic!("{local} is missing"))
}

/// Asks the Helper for the socket list as the user `caller`, and reads its
/// reply as the app would.
fn ask(caller: u32) -> Reply {
    let request = Request::ReadSockets {};
    decode_reply(&answer(&encode_request(&request), caller), &request).unwrap()
}

#[test]
fn the_root_read_run_as_this_user_gives_this_users_own_sockets() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();

    let sockets = read_sockets().expect("macOS gives the socket list");

    let socket = listening_socket_of(&listener, &sockets);
    assert_eq!(socket.pid, std::process::id());
    // The unique id the kernel recorded is this Process's, so the app can
    // name exactly this Process as the owner.
    assert_eq!(
        socket.pid_version,
        pid_version(std::process::id()).available().copied()
    );
    assert!(socket.pid_version.is_some());
    assert_eq!(socket.remote, None);
    assert!(socket.age_ticks.is_some(), "{socket:?}");
}

#[test]
fn a_udp_socket_also_carries_the_unique_id_of_its_process() {
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let local = udp.local_addr().unwrap();

    let sockets = read_sockets().unwrap();

    let socket = sockets
        .iter()
        .find(|socket| socket.local == local && socket.protocol == Protocol::Udp)
        .unwrap_or_else(|| panic!("{local} is missing"));
    assert_eq!(
        socket.pid_version,
        pid_version(std::process::id()).available().copied()
    );
    assert!(socket.pid_version.is_some());
}

#[test]
fn a_socket_keeps_its_id_from_read_to_read_though_each_read_connects_anew() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();

    let first = read_sockets().unwrap();
    let second = read_sockets().unwrap();

    let id = listening_socket_of(&listener, &first).id;
    assert_eq!(listening_socket_of(&listener, &second).id, id);
    assert_ne!(listening_socket_of(&other, &second).id, id);
}

#[test]
fn the_helper_gives_root_the_socket_list() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();

    let Reply::Sockets(Ok(list)) = ask(ROOT) else {
        panic!("no socket list");
    };

    assert!(!list.cut_short);
    listening_socket_of(&listener, &list.sockets);
}

#[test]
fn the_helper_refuses_the_socket_list_to_a_user_who_is_not_an_admin() {
    for uid in [DAEMON, NOBODY] {
        assert_eq!(
            ask(uid),
            Reply::Refused(ProtocolError::NotYourSockets { uid })
        );
    }
}
