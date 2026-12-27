//! The byte counts the Helper reads as root, read here as this user: the same
//! code then gives this user's own sockets, so no test needs root, XPC or an
//! installed Helper. Each test looks only at sockets it opens.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};

use chibechi_helper::libproc::pid_version;
use chibechi_helper::protocol::{ProtocolError, Reply, Request, decode_reply, encode_request};
use chibechi_helper::server::answer;
use chibechi_helper::traffic::{SocketTraffic, TrafficList, read_traffic};

const ROOT: u32 = 0;
const DAEMON: u32 = 1;
const NOBODY: u32 = 4_294_967_294;

/// Asks the Helper for the byte counts as the user `caller`, and reads its
/// reply as the app would.
fn ask(caller: u32) -> Reply {
    let request = Request::ReadTraffic {};
    decode_reply(&answer(&encode_request(&request), caller), &request).unwrap()
}

/// The sockets of this test program in `after` that `before` did not have.
fn opened_since<'a>(before: &TrafficList, after: &'a TrafficList) -> Vec<&'a SocketTraffic> {
    after
        .sockets
        .iter()
        .filter(|socket| socket.pid == std::process::id())
        .filter(|socket| before.sockets.iter().all(|old| old.id != socket.id))
        .collect()
}

// One test, because the tests of a file share a PID and would see each
// other's sockets.
#[test]
fn a_socket_counts_what_it_sends_to_the_network_but_not_loopback() {
    const LOOPBACK_BYTES: usize = 100_000;
    const NETWORK_BYTES: usize = 64_000;
    let before = read_traffic().expect("macOS gives the byte counts");

    // 100 KB to another socket of this program, over loopback.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    client.write_all(&vec![0; LOOPBACK_BYTES]).unwrap();
    server.read_exact(&mut vec![0; LOOPBACK_BYTES]).unwrap();
    // 64 KB over the network, to TEST-NET-1 (RFC 5737), which no host
    // answers. It fails on a Mac with no network.
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    let sent_to_network =
        (0..NETWORK_BYTES / 8_000).all(|_| udp.send_to(&[0; 8_000], "192.0.2.1:9").is_ok());

    let first = read_traffic().unwrap();
    let second = read_traffic().unwrap();

    let opened = opened_since(&before, &first);
    assert_eq!(opened.len(), 4, "{opened:?}");
    let version = pid_version(std::process::id()).available().copied();
    for socket in &opened {
        assert_eq!(Some(socket.pid_version), version);
        assert!(socket.start_ticks > before.read_at_ticks, "{socket:?}");
        assert!(socket.start_ticks <= first.read_at_ticks, "{socket:?}");
        // Each read connects anew, and still names the socket the same.
        assert!(second.sockets.iter().any(|again| again.id == socket.id));
    }
    let sent: u64 = opened.iter().map(|socket| socket.sent).sum();
    assert!(
        sent < (NETWORK_BYTES + LOOPBACK_BYTES) as u64,
        "loopback was counted: {sent}"
    );
    if sent_to_network {
        assert!(sent >= NETWORK_BYTES as u64, "{sent} bytes counted");
    }
}

#[test]
fn the_helper_gives_root_the_byte_counts_and_refuses_a_user_who_is_not_an_admin() {
    assert!(matches!(ask(ROOT), Reply::Traffic(Ok(_))));
    for uid in [DAEMON, NOBODY] {
        assert_eq!(
            ask(uid),
            Reply::Refused(ProtocolError::NotYourSockets { uid })
        );
    }
}
