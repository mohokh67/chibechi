//! The messages between the app and the Helper, and the rules each side
//! checks on what it receives.

use chibechi_core::{
    ActionError, PortList, ProcessAction, Protocol, Signal, TcpState, Unavailable, Value,
};
use chibechi_helper::detail::{Counters, Descriptor, Detail, MemorySizes, ThreadTime};
use chibechi_helper::libproc::Usage;
use chibechi_helper::protocol::{
    MAX_PID, MAX_PIDS, MAX_REPLY_BYTES, MAX_REQUEST_BYTES, MAX_SOCKETS, ProcessUsage,
    ProtocolError, Reply, Request, SocketList, VERSION, decode_reply, decode_request, encode_reply,
    encode_request,
};
use chibechi_helper::sockets::Found;
use chibechi_helper::traffic::{SocketTraffic, TrafficList};

fn read_usage(pids: &[u32]) -> Request {
    Request::ReadUsage {
        pids: pids.to_vec(),
    }
}

/// A message of this version with `body`, as JSON.
fn message(body: &str) -> Vec<u8> {
    format!(r#"{{"version":{VERSION},"body":{body}}}"#).into_bytes()
}

const READ_DETAIL: Request = Request::ReadDetail {
    pid: 400,
    pid_version: 7,
};

/// The Process Detail of a Process of the user, as the Helper reads it.
fn detail() -> Detail {
    Detail {
        command_line: Value::Available(vec!["/usr/sbin/sshd".into(), "-i".into()]),
        environment: Value::Available(vec!["API_KEY=secret-value".into()]),
        threads: Value::Available(vec![ThreadTime {
            id: 9,
            name: "main".into(),
            cpu_nanos: 1_500_000,
        }]),
        open_files: Value::Available(vec![Descriptor {
            descriptor: 0,
            kind: 1,
            path: Some("/dev/null".into()),
        }]),
        memory: Value::Available(MemorySizes {
            footprint: 1_000_000,
            resident: 2_000_000,
            compressed: 0,
        }),
        counters: Value::Available(Counters {
            page_faults: 4_000,
            context_switches: 300,
        }),
    }
}

fn usage() -> Usage {
    Usage {
        started_at: 1_000,
        cpu_ticks: 2_000,
        footprint_bytes: 3_000_000,
        disk_read_bytes: 40_000_000,
        disk_written_bytes: 5_000_000,
        threads: Value::Available(4.0),
    }
}

fn malformed(result: Result<impl std::fmt::Debug, ProtocolError>) -> bool {
    matches!(result, Err(ProtocolError::Malformed(_)))
}

#[test]
fn the_helper_reads_the_request_the_app_wrote() {
    let request = read_usage(&[0, 1, 400, MAX_PID]);

    assert_eq!(decode_request(&encode_request(&request)), Ok(request));
}

#[test]
fn the_helper_reads_only_json_of_its_own_version_and_shape() {
    for bytes in [
        b"".to_vec(),
        b"not json".to_vec(),
        br#"{"job":"read_usage","pids":[1]}"#.to_vec(),
        format!(r#"{{"version":{VERSION},"body":{{"job":"read_usage","pids":[1]}},"extra":1}}"#)
            .into_bytes(),
        message(r#"{"job":"read_usage","pids":[1],"extra":1}"#),
        message(r#"{"job":"kill","pids":[1]}"#),
        message(r#"{"job":"read_usage","pids":[-1]}"#),
        message(r#"{"job":"read_usage","pids":["1"]}"#),
        message(r#"{"job":"read_usage","pids":[4294967296]}"#),
        message(r#"{"job":"read_detail","pid":1}"#),
        message(r#"{"job":"read_detail","pid":1,"pid_version":2,"environment":true}"#),
    ] {
        assert!(
            malformed(decode_request(&bytes)),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }
    let next = VERSION + 1;
    assert_eq!(
        decode_request(
            format!(r#"{{"version":{next},"body":{{"job":"read_usage","pids":[1]}}}}"#).as_bytes()
        ),
        Err(ProtocolError::WrongVersion { version: next })
    );
    assert_eq!(
        decode_request(br#"{"version":1,"body":{"job":"read_usage","pids":[1]}}"#),
        Err(ProtocolError::WrongVersion { version: 1 })
    );
}

#[test]
fn the_helper_reads_a_process_detail_request_for_one_valid_pid() {
    assert_eq!(
        decode_request(&encode_request(&READ_DETAIL)),
        Ok(READ_DETAIL)
    );
    let out_of_range = Request::ReadDetail {
        pid: MAX_PID + 1,
        pid_version: 7,
    };
    assert_eq!(
        decode_request(&encode_request(&out_of_range)),
        Err(ProtocolError::PidOutOfRange { pid: MAX_PID + 1 })
    );
}

#[test]
fn the_app_reads_the_process_detail_the_helper_wrote() {
    for reply in [
        Reply::Detail(Some(detail())),
        Reply::Detail(Some(Detail {
            counters: Value::Unavailable(Unavailable::MacOsError("proc_pidinfo: gone".into())),
            ..detail()
        })),
        // The PID named another Process by the time the Helper read it.
        Reply::Detail(None),
        Reply::Refused(ProtocolError::NotYourProcess { pid: 400 }),
    ] {
        assert_eq!(decode_reply(&encode_reply(&reply), &READ_DETAIL), Ok(reply));
    }
}

#[test]
fn a_reply_of_another_kind_is_never_read_as_the_answer() {
    let usage = Reply::Usage(vec![ProcessUsage {
        pid: 400,
        usage: Ok(usage()),
    }]);

    assert_eq!(
        decode_reply(&encode_reply(&usage), &READ_DETAIL),
        Err(ProtocolError::WrongReply)
    );
    assert_eq!(
        decode_reply(
            &encode_reply(&Reply::Detail(Some(detail()))),
            &read_usage(&[400])
        ),
        Err(ProtocolError::WrongReply)
    );
}

#[test]
fn the_debug_text_of_a_process_detail_never_shows_environment_values() {
    let text = format!("{:?}", Reply::Detail(Some(detail())));

    assert!(!text.contains("secret-value"), "{text}");
    assert!(text.contains("1 variables"), "{text}");
}

#[test]
fn the_helper_refuses_a_request_larger_than_its_limit_before_reading_it() {
    let bytes = vec![b' '; MAX_REQUEST_BYTES + 1];

    assert_eq!(
        decode_request(&bytes),
        Err(ProtocolError::TooLarge {
            bytes: MAX_REQUEST_BYTES + 1,
            limit: MAX_REQUEST_BYTES
        })
    );
}

#[test]
fn the_helper_reads_only_valid_pids_each_named_once() {
    let too_many: Vec<u32> = (0..=MAX_PIDS as u32).collect();
    let cases = [
        (
            read_usage(&too_many),
            ProtocolError::TooManyPids {
                count: MAX_PIDS + 1,
            },
        ),
        (
            read_usage(&[1, MAX_PID + 1]),
            ProtocolError::PidOutOfRange { pid: MAX_PID + 1 },
        ),
        (
            read_usage(&[1, u32::MAX]),
            ProtocolError::PidOutOfRange { pid: u32::MAX },
        ),
        (
            read_usage(&[1, 2, 1]),
            ProtocolError::RepeatedPid { pid: 1 },
        ),
    ];
    for (request, error) in cases {
        assert_eq!(decode_request(&encode_request(&request)), Err(error));
    }
}

#[test]
fn the_app_reads_the_reply_the_helper_wrote() {
    let request = read_usage(&[1, 2, 3]);
    let reply = Reply::Usage(vec![
        ProcessUsage {
            pid: 1,
            usage: Ok(usage()),
        },
        ProcessUsage {
            pid: 2,
            usage: Err(Unavailable::MacOsError(String::from(
                "proc_pid_rusage: No such process (os error 3)",
            ))),
        },
        ProcessUsage {
            pid: 3,
            usage: Ok(Usage {
                threads: Value::Unavailable(Unavailable::NeedsHelper),
                ..usage()
            }),
        },
    ]);

    assert_eq!(decode_reply(&encode_reply(&reply), &request), Ok(reply));
}

#[test]
fn the_app_reads_why_the_helper_refused_a_request() {
    let reply = Reply::Refused(ProtocolError::RepeatedPid { pid: 1 });

    assert_eq!(
        decode_reply(&encode_reply(&reply), &read_usage(&[1, 1])),
        Ok(reply)
    );
}

#[test]
fn the_app_accepts_only_a_reply_about_exactly_the_processes_it_asked_about() {
    let reply = |pids: &[u32]| {
        encode_reply(&Reply::Usage(
            pids.iter()
                .map(|&pid| ProcessUsage {
                    pid,
                    usage: Ok(usage()),
                })
                .collect(),
        ))
    };
    let request = read_usage(&[1, 2]);

    for pids in [&[][..], &[1], &[2, 1], &[1, 2, 3], &[1, 1]] {
        assert_eq!(
            decode_reply(&reply(pids), &request),
            Err(ProtocolError::WrongProcesses),
            "{pids:?}"
        );
    }
}

#[test]
fn the_app_reads_only_replies_of_its_own_version_and_shape() {
    let request = read_usage(&[1]);

    assert!(malformed(decode_reply(b"[]", &request)));
    assert!(malformed(decode_reply(
        &message(r#"{"usage":[{"pid":1,"usage":{"Ok":{"started_at":1}}}]}"#),
        &request
    )));
    assert_eq!(
        decode_reply(br#"{"version":7,"body":{"usage":[]}}"#, &request),
        Err(ProtocolError::WrongVersion { version: 7 })
    );
}

#[test]
fn a_helper_from_before_disk_totals_gives_no_answer_the_app_could_read_as_0() {
    let request = read_usage(&[1]);
    // Usage as a Helper of version 5 writes it.
    let usage = r#"{"usage":[{"pid":1,"usage":{"Ok":{"started_at":1,"cpu_ticks":2,"footprint_bytes":3,"threads":{"available":4.0}}}}]}"#;
    let refusal = format!(r#"{{"refused":{{"wrong_version":{{"version":{VERSION}}}}}}}"#);

    // What it sends back for a newer request, and what it would send for its
    // own version.
    for body in [refusal.as_str(), usage] {
        let reply = format!(r#"{{"version":5,"body":{body}}}"#);
        assert_eq!(
            decode_reply(reply.as_bytes(), &request),
            Err(ProtocolError::WrongVersion { version: 5 })
        );
    }
    // Missing totals are never filled in, whatever version the reply claims.
    assert!(malformed(decode_reply(&message(usage), &request)));
}

#[test]
fn the_usage_of_the_most_processes_fits_in_one_reply() {
    let pids: Vec<u32> = (MAX_PID + 1 - MAX_PIDS as u32..=MAX_PID).collect();
    let widest = Usage {
        started_at: u64::MAX,
        cpu_ticks: u64::MAX,
        footprint_bytes: u64::MAX,
        disk_read_bytes: u64::MAX,
        disk_written_bytes: u64::MAX,
        threads: Value::Available(f64::from(i32::MAX)),
    };
    let reply = Reply::Usage(
        pids.iter()
            .map(|&pid| ProcessUsage {
                pid,
                usage: Ok(widest.clone()),
            })
            .collect(),
    );

    let bytes = encode_reply(&reply);

    assert!(bytes.len() < MAX_REPLY_BYTES, "{} bytes", bytes.len());
    assert_eq!(decode_reply(&bytes, &read_usage(&pids)), Ok(reply));
}

fn run_action(pid: u32, action: ProcessAction) -> Request {
    Request::RunAction {
        pid,
        pid_version: 40_000,
        action,
    }
}

#[test]
fn the_helper_reads_each_of_the_five_process_actions_the_app_wrote() {
    for action in [
        ProcessAction::Quit,
        ProcessAction::ForceKill,
        ProcessAction::Suspend,
        ProcessAction::Resume,
        ProcessAction::SendSignal(Signal::SIGUSR1),
    ] {
        let request = run_action(400, action);

        assert_eq!(decode_request(&encode_request(&request)), Ok(request));
    }
}

#[test]
fn the_helper_reads_only_the_five_process_actions_and_nothing_else() {
    for bytes in [
        message(r#"{"job":"run_action","pid":400,"pid_version":1,"action":"kill"}"#),
        message(r#"{"job":"run_action","pid":400,"pid_version":1,"action":"SIGKILL"}"#),
        message(r#"{"job":"run_action","pid":400,"pid_version":1,"action":{"send_signal":9}}"#),
        message(
            r#"{"job":"run_action","pid":400,"pid_version":1,"action":{"send_signal":"SIG0"}}"#,
        ),
        message(
            r#"{"job":"run_action","pid":400,"pid_version":1,"action":{"send_signal":"SIGHUP","extra":1}}"#,
        ),
        message(r#"{"job":"run_action","pid":400,"pid_version":1,"action":"quit","extra":1}"#),
        message(r#"{"job":"run_action","pid":400,"action":"quit"}"#),
        message(r#"{"job":"run_action","pid":400,"pid_version":-1,"action":"quit"}"#),
        message(r#"{"job":"exec","path":"/bin/sh"}"#),
    ] {
        assert!(
            malformed(decode_request(&bytes)),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

#[test]
fn the_helper_never_acts_on_a_critical_process_or_an_invalid_pid() {
    let cases = [
        (0, ProtocolError::CriticalProcess { pid: 0 }),
        (1, ProtocolError::CriticalProcess { pid: 1 }),
        (
            MAX_PID + 1,
            ProtocolError::PidOutOfRange { pid: MAX_PID + 1 },
        ),
        (u32::MAX, ProtocolError::PidOutOfRange { pid: u32::MAX }),
    ];
    for (pid, error) in cases {
        let request = run_action(pid, ProcessAction::ForceKill);

        assert_eq!(decode_request(&encode_request(&request)), Err(error));
    }
}

#[test]
fn the_app_reads_what_came_of_a_process_action() {
    let request = run_action(400, ProcessAction::Suspend);

    for reply in [
        Reply::Action(Ok(())),
        Reply::Action(Err(ActionError::Ended)),
        Reply::Action(Err(ActionError::MacOsError(String::from(
            "Operation not permitted (os error 1)",
        )))),
        Reply::Refused(ProtocolError::NotAdmin { uid: 501 }),
    ] {
        assert_eq!(decode_reply(&encode_reply(&reply), &request), Ok(reply));
    }
}

#[test]
fn the_app_accepts_only_the_kind_of_reply_that_answers_its_request() {
    let action = run_action(400, ProcessAction::Suspend);
    let usage = Reply::Usage(vec![ProcessUsage {
        pid: 400,
        usage: Ok(usage()),
    }]);

    assert_eq!(
        decode_reply(&encode_reply(&usage), &action),
        Err(ProtocolError::WrongReply)
    );
    assert_eq!(
        decode_reply(&encode_reply(&Reply::Action(Ok(()))), &read_usage(&[400])),
        Err(ProtocolError::WrongReply)
    );
}

const READ_SOCKETS: Request = Request::ReadSockets {};

/// sshd's Listening Port, as the Helper reads it.
fn found(id: u64) -> Found {
    Found {
        id,
        protocol: Protocol::Tcp(TcpState::Listen),
        local: "0.0.0.0:22".parse().unwrap(),
        remote: None,
        pid: 400,
        pid_version: Some(10_400),
        bytes_in: 0,
        bytes_out: 0,
        start_ticks: Some(1_000_000),
        age_ticks: Some(2_000),
    }
}

/// A socket whose every field takes as much JSON as it can.
fn longest_found() -> Found {
    let widest = "[ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff]:65535"
        .parse()
        .unwrap();
    Found {
        id: u64::MAX,
        protocol: Protocol::Tcp(TcpState::SynReceived),
        local: widest,
        remote: Some(widest),
        pid: u32::MAX,
        pid_version: Some(u32::MAX),
        bytes_in: u64::MAX,
        bytes_out: u64::MAX,
        start_ticks: Some(u64::MAX),
        age_ticks: Some(u64::MAX),
    }
}

#[test]
fn the_helper_reads_a_socket_list_request_that_names_nothing() {
    assert_eq!(
        decode_request(&encode_request(&READ_SOCKETS)),
        Ok(READ_SOCKETS)
    );
    assert_eq!(
        decode_request(&message(r#"{"job":"read_sockets"}"#)),
        Ok(READ_SOCKETS)
    );
    for bytes in [
        message(r#"{"job":"read_sockets","extra":1}"#),
        message(r#"{"job":"read_sockets","pid":1}"#),
        message(r#"{"job":"read_sockets","uid":0}"#),
    ] {
        assert!(
            malformed(decode_request(&bytes)),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

#[test]
fn the_app_reads_the_socket_list_the_helper_wrote() {
    for reply in [
        Reply::Sockets(Ok(SocketList {
            sockets: vec![
                found(1),
                Found {
                    protocol: Protocol::Tcp(TcpState::Established),
                    remote: Some("[2a04:4e42::1]:443".parse().unwrap()),
                    pid_version: None,
                    start_ticks: None,
                    age_ticks: None,
                    ..found(2)
                },
            ],
            cut_short: false,
        })),
        Reply::Sockets(Ok(SocketList {
            sockets: Vec::new(),
            cut_short: false,
        })),
        Reply::Sockets(Err(Unavailable::MacOsError(
            "connect to the network statistics: busy".into(),
        ))),
        Reply::Refused(ProtocolError::NotYourSockets { uid: 501 }),
    ] {
        assert_eq!(
            decode_reply(&encode_reply(&reply), &READ_SOCKETS),
            Ok(reply)
        );
    }
}

#[test]
fn a_socket_list_answers_only_a_socket_list_request() {
    let sockets = Reply::Sockets(Ok(SocketList::capped(vec![found(1)])));

    assert_eq!(
        decode_reply(&encode_reply(&sockets), &READ_DETAIL),
        Err(ProtocolError::WrongReply)
    );
    assert_eq!(
        decode_reply(&encode_reply(&Reply::Detail(None)), &READ_SOCKETS),
        Err(ProtocolError::WrongReply)
    );
}

#[test]
fn a_socket_list_longer_than_the_limit_is_cut_short_and_says_so() {
    let list = SocketList::capped(vec![found(1); MAX_SOCKETS + 1]);
    assert_eq!(list.sockets.len(), MAX_SOCKETS);
    assert!(list.cut_short);

    let list = SocketList::capped(vec![found(1); 3]);
    assert_eq!(list.sockets.len(), 3);
    assert!(!list.cut_short);
}

#[test]
fn a_cut_leaves_out_connections_before_any_listening_port() {
    let connection = |id| Found {
        protocol: Protocol::Tcp(TcpState::Established),
        remote: Some("203.0.113.5:443".parse().unwrap()),
        ..found(id)
    };
    let no_port = Found {
        local: "0.0.0.0:0".parse().unwrap(),
        ..found(u64::MAX)
    };
    // The kernel's order puts the Listening Ports last.
    let mut sockets = vec![no_port];
    sockets.extend((0..MAX_SOCKETS as u64).map(connection));
    sockets.extend((1_000_000..1_000_010).map(found));

    let list = SocketList::capped(sockets);

    assert!(list.cut_short);
    assert_eq!(list.sockets.len(), MAX_SOCKETS);
    let ids: Vec<u64> = list.sockets.iter().map(|socket| socket.id).collect();
    // Every Listening Port, then Connections, each in the order read; the
    // socket the Ports page does not show goes first.
    assert_eq!(ids[..10], (1_000_000..1_000_010).collect::<Vec<_>>());
    assert_eq!(ids[10..], (0..MAX_SOCKETS as u64 - 10).collect::<Vec<_>>());
    assert!(
        list.sockets[..10]
            .iter()
            .all(|socket| socket.port_list() == Some(PortList::ListeningPorts))
    );
}

#[test]
fn a_full_socket_list_fits_in_one_reply() {
    let reply = Reply::Sockets(Ok(SocketList::capped(vec![
        longest_found();
        MAX_SOCKETS + 1
    ])));

    let bytes = encode_reply(&reply);

    assert!(bytes.len() < MAX_REPLY_BYTES, "{} bytes", bytes.len());
    assert_eq!(decode_reply(&bytes, &READ_SOCKETS), Ok(reply));
}

#[test]
fn the_app_refuses_a_socket_list_longer_than_the_limit() {
    let reply = Reply::Sockets(Ok(SocketList {
        sockets: vec![found(1); MAX_SOCKETS + 1],
        cut_short: false,
    }));

    assert_eq!(
        decode_reply(&encode_reply(&reply), &READ_SOCKETS),
        Err(ProtocolError::TooManySockets {
            count: MAX_SOCKETS + 1
        })
    );
}

const READ_TRAFFIC: Request = Request::ReadTraffic {};

/// A socket of sshd, as the Helper reads its byte counts.
fn moved(id: u64) -> SocketTraffic {
    SocketTraffic {
        id,
        pid: 400,
        pid_version: 10_400,
        received: 5_000,
        sent: 700,
        start_ticks: 1_000_000,
    }
}

fn traffic(sockets: Vec<SocketTraffic>) -> TrafficList {
    TrafficList {
        read_at_ticks: 2_000_000,
        sockets,
    }
}

#[test]
fn the_helper_reads_a_byte_count_request_that_names_nothing() {
    assert_eq!(
        decode_request(&encode_request(&READ_TRAFFIC)),
        Ok(READ_TRAFFIC)
    );
    for bytes in [
        message(r#"{"job":"read_traffic","extra":1}"#),
        message(r#"{"job":"read_traffic","pid":1}"#),
        message(r#"{"job":"read_traffic","uid":0}"#),
    ] {
        assert!(
            malformed(decode_request(&bytes)),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

#[test]
fn the_app_reads_the_byte_counts_the_helper_wrote() {
    for reply in [
        Reply::Traffic(Ok(traffic(vec![moved(1), moved(2)]))),
        Reply::Traffic(Ok(traffic(Vec::new()))),
        Reply::Traffic(Err(Unavailable::MacOsError(
            "connect to the network statistics: busy".into(),
        ))),
        Reply::Refused(ProtocolError::NotYourSockets { uid: 501 }),
    ] {
        assert_eq!(
            decode_reply(&encode_reply(&reply), &READ_TRAFFIC),
            Ok(reply)
        );
    }
}

#[test]
fn byte_counts_answer_only_a_byte_count_request() {
    let traffic = Reply::Traffic(Ok(traffic(vec![moved(1)])));
    let sockets = Reply::Sockets(Ok(SocketList::capped(vec![found(1)])));

    assert_eq!(
        decode_reply(&encode_reply(&traffic), &READ_SOCKETS),
        Err(ProtocolError::WrongReply)
    );
    assert_eq!(
        decode_reply(&encode_reply(&sockets), &READ_TRAFFIC),
        Err(ProtocolError::WrongReply)
    );
}

#[test]
fn too_many_sockets_give_no_byte_counts_rather_than_a_part_of_them() {
    let full = traffic(vec![moved(1); MAX_SOCKETS]);
    assert_eq!(full.clone().whole(), Ok(full));

    let too_many = traffic(vec![moved(1); MAX_SOCKETS + 1]);
    assert!(matches!(
        too_many.clone().whole(),
        Err(Unavailable::MacOsError(_))
    ));
    // The app does not trust the Helper to keep to it.
    assert_eq!(
        decode_reply(&encode_reply(&Reply::Traffic(Ok(too_many))), &READ_TRAFFIC),
        Err(ProtocolError::TooManySockets {
            count: MAX_SOCKETS + 1
        })
    );
}

#[test]
fn full_byte_counts_fit_in_one_reply() {
    let widest = SocketTraffic {
        id: u64::MAX,
        pid: u32::MAX,
        pid_version: u32::MAX,
        received: u64::MAX,
        sent: u64::MAX,
        start_ticks: u64::MAX,
    };
    let reply = Reply::Traffic(Ok(TrafficList {
        read_at_ticks: u64::MAX,
        sockets: vec![widest; MAX_SOCKETS],
    }));

    let bytes = encode_reply(&reply);

    assert!(bytes.len() < MAX_REPLY_BYTES, "{} bytes", bytes.len());
    assert_eq!(decode_reply(&bytes, &READ_TRAFFIC), Ok(reply));
}

#[test]
fn a_helper_from_before_byte_counts_gives_no_answer_the_app_could_read_as_0() {
    // What a Helper of version 4 sends back for any newer request.
    let refusal = format!(
        r#"{{"version":4,"body":{{"refused":{{"wrong_version":{{"version":{VERSION}}}}}}}}}"#
    );

    assert_eq!(
        decode_reply(refusal.as_bytes(), &READ_TRAFFIC),
        Err(ProtocolError::WrongVersion { version: 4 })
    );
}
