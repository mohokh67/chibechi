//! The version check's request against a local stub server on 127.0.0.1,
//! never the real internet: what ChiBeChi sends, and what the user sees for
//! each answer.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::SystemTime;

use chibechi::latest_release;
use chibechi_core::{ReleaseResponse, Settings, Timestamp, VersionCheck, VersionCheckError};

const PATH: &str = "/repos/mohokh67/chibechi/releases/latest";

/// Serves one HTTP request with `status` and `body`, and returns the URL to
/// ask and a thread that ends with the request as the server saw it.
fn stub_server(status: &'static str, body: &'static str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}{PATH}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let request = read_request(&stream);
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        request
    });
    (url, server)
}

/// The request line and headers, up to the blank line that ends them.
fn read_request(stream: &TcpStream) -> String {
    let mut request = String::new();
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" || line.is_empty() {
            return request;
        }
        request.push_str(&line);
    }
}

fn check_with(
    response: Result<ReleaseResponse, String>,
) -> (VersionCheck, Result<(), VersionCheckError>) {
    let mut check = VersionCheck::default();
    let recorded = check.record(Timestamp::from(SystemTime::now()), response);
    (check, recorded)
}

#[test]
fn the_request_carries_nothing_about_the_user_or_the_mac() {
    let (url, server) = stub_server("404 Not Found", "{}");

    latest_release::fetch(&url).unwrap();
    let request = server.join().unwrap();

    let mut lines: Vec<String> = request.lines().map(str::to_ascii_lowercase).collect();
    let request_line = lines.remove(0);
    lines.sort();
    let host = format!("host: {}", url.split('/').nth(2).unwrap());
    assert_eq!(request_line, format!("get {PATH} http/1.1"));
    assert_eq!(
        lines,
        [
            "accept: application/vnd.github+json".to_owned(),
            host,
            "user-agent: chibechi".to_owned(),
        ]
    );
}

#[test]
fn a_newer_release_from_github_shows_a_notice() {
    let (url, server) = stub_server(
        "200 OK",
        r#"{"tag_name": "v99.0.0", "name": "ChiBeChi 99.0.0", "draft": false}"#,
    );

    let (check, recorded) = check_with(latest_release::fetch(&url));
    server.join().unwrap();

    assert_eq!(recorded, Ok(()));
    let release = check
        .notice(&Settings::default(), env!("CARGO_PKG_VERSION"))
        .expect("99.0.0 is newer than this build");
    assert_eq!(release.version, "99.0.0");
    assert_eq!(
        release.url,
        "https://github.com/mohokh67/chibechi/releases/tag/v99.0.0"
    );
}

#[test]
fn a_private_repository_shows_no_notice_and_no_error() {
    let (url, server) = stub_server("404 Not Found", r#"{"message": "Not Found"}"#);

    let (check, recorded) = check_with(latest_release::fetch(&url));
    server.join().unwrap();

    assert_eq!(recorded, Ok(()));
    assert_eq!(
        check.notice(&Settings::default(), env!("CARGO_PKG_VERSION")),
        None
    );
}

#[test]
fn no_server_is_an_error_not_a_crash() {
    // Bind, then close, so nothing listens on this port.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    let (check, recorded) = check_with(latest_release::fetch(&format!(
        "http://127.0.0.1:{port}{PATH}"
    )));

    assert!(matches!(recorded, Err(VersionCheckError::NoAnswer(_))));
    assert_eq!(
        check.notice(&Settings::default(), env!("CARGO_PKG_VERSION")),
        None
    );
}
