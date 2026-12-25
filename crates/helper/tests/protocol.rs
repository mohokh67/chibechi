//! The messages between the app and the Helper, and the rules each side
//! checks on what it receives.

use chibechi_core::{Unavailable, Value};
use chibechi_helper::libproc::Usage;
use chibechi_helper::protocol::{
    MAX_PID, MAX_PIDS, MAX_REQUEST_BYTES, ProcessUsage, ProtocolError, Reply, Request,
    decode_reply, decode_request, encode_reply, encode_request,
};

fn read_usage(pids: &[u32]) -> Request {
    Request::ReadUsage {
        pids: pids.to_vec(),
    }
}

fn usage() -> Usage {
    Usage {
        started_at: 1_000,
        cpu_ticks: 2_000,
        footprint_bytes: 3_000_000,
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
        &b""[..],
        b"not json",
        br#"{"job":"read_usage","pids":[1]}"#,
        br#"{"version":1,"body":{"job":"read_usage","pids":[1]},"extra":1}"#,
        br#"{"version":1,"body":{"job":"read_usage","pids":[1],"extra":1}}"#,
        br#"{"version":1,"body":{"job":"kill","pids":[1]}}"#,
        br#"{"version":1,"body":{"job":"read_usage","pids":[-1]}}"#,
        br#"{"version":1,"body":{"job":"read_usage","pids":["1"]}}"#,
        br#"{"version":1,"body":{"job":"read_usage","pids":[4294967296]}}"#,
    ] {
        assert!(
            malformed(decode_request(bytes)),
            "{}",
            String::from_utf8_lossy(bytes)
        );
    }
    assert_eq!(
        decode_request(br#"{"version":2,"body":{"job":"read_usage","pids":[1]}}"#),
        Err(ProtocolError::WrongVersion { version: 2 })
    );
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
        br#"{"version":1,"body":{"usage":[{"pid":1,"usage":{"Ok":{"started_at":1}}}]}}"#,
        &request
    )));
    assert_eq!(
        decode_reply(br#"{"version":7,"body":{"usage":[]}}"#, &request),
        Err(ProtocolError::WrongVersion { version: 7 })
    );
}
